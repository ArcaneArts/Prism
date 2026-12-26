use prism_core::{Platform, WorkerRuntimeConfig};
use prism_crypto::sign_relay_challenge;
use prism_protocol::{AuthResponse, BootstrapRequest, LoginRequest, RelaySettingsDto, UserDto};
use prism_relay::{RelayConfig, RelayHandle};
use prism_worker_lib::PrismWorkerHandle;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

async fn upload_through_relay(http: &reqwest::Client, base: &str, relay: &str, bearer: &str) {
    let folder = tempfile::tempdir().unwrap();
    let request = |method, route: &str| {
        http.request(method, format!("{base}/api/v1/{route}"))
            .header("Origin", "https://client.example")
            .header("X-Prism-Relay-Token", relay)
            .bearer_auth(bearer)
    };
    let post = |route: &str, body: Value| {
        let pending = request(Method::POST, route).json(&body);
        async move {
            pending
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    let source = post(
        "admin/sources",
        json!({
            "name": "Uploads", "driver_kind": "local_fs", "root_path_or_prefix": folder.path(),
            "access_mode": "read_write", "watch_enabled": false
        }),
    )
    .await;
    let library = post(
        "admin/libraries",
        json!({
            "name": "Media", "content_type": "mixed",
            "sources": [{"source_id": source["id"], "priority": 0, "include_globs": [],
                         "exclude_globs": [], "allow_uploads": true}]
        }),
    )
    .await;
    let chunk_size = 5 * 1024 * 1024;
    let mut original = vec![0x5a; chunk_size];
    original.extend_from_slice(b"tail");
    let session = post(
        "uploads",
        json!({
            "target_library_id": library["id"], "target_source_id": source["id"],
            "relative_path": "remote.srt", "plaintext_size_bytes": original.len()
        }),
    )
    .await;
    let route = format!("uploads/{}", session["upload_id"].as_str().unwrap());
    for (offset, end) in [(0, chunk_size), (chunk_size, original.len())] {
        let response = request(Method::PATCH, &route)
            .header("Content-Type", "application/octet-stream")
            .header("Upload-Offset", offset)
            .body(original[offset..end].to_vec())
            .send()
            .await
            .unwrap();
        let progress = request(Method::HEAD, &route).send().await.unwrap();
        for result in [response, progress] {
            assert_eq!(result.status(), StatusCode::NO_CONTENT);
            assert_eq!(result.headers()["upload-offset"], end.to_string());
            assert!(result.headers()["access-control-expose-headers"]
                .to_str()
                .unwrap()
                .split(',')
                .any(|name| name.trim().eq_ignore_ascii_case("upload-offset")));
        }
    }
    post(&format!("{route}/complete"), json!({"parts": []})).await;
    assert!(std::fs::read(folder.path().join("remote.srt")).unwrap() == original);
}

#[tokio::test]
async fn relay_one_to_one_linkage_gate_forwarding_and_revocation() {
    let data_dir = tempfile::tempdir().unwrap();
    let worker_secret = "super-secret-relay-shared-key".to_string();

    // 1. Start standalone 1:1 prism-relay
    let relay = RelayHandle::start(RelayConfig {
        bind_addr: "127.0.0.1:0".parse().unwrap(),
        worker_secret: worker_secret.clone(),
    })
    .await
    .unwrap();
    let relay_base = format!("http://{}", relay.local_addr);

    // 2. Start prism-worker (direct connection works with zero relay configured!)
    let worker = PrismWorkerHandle::start(
        WorkerRuntimeConfig {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            data_dir: data_dir.path().to_path_buf(),
            database_url: None,
            display_name: "Relay Test Worker".into(),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    let worker_base = format!("http://{}", worker.local_addr);
    let http = reqwest::Client::new();

    // Direct bootstrap works with zero relay configured
    let admin: AuthResponse = http
        .post(format!("{worker_base}/api/v1/auth/bootstrap"))
        .json(&BootstrapRequest {
            setup_token: None,
            username: "admin".into(),
            display_name: "Admin".into(),
            password: "admin-password".into(),
            worker_display_name: None,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    // 3. Configure worker's single optional 1:1 relay
    http.put(format!("{worker_base}/api/v1/admin/settings/relay"))
        .bearer_auth(&admin.access_token)
        .json(&RelaySettingsDto {
            enabled: true,
            relay_url: Some(relay_base.clone()),
            worker_secret: Some(worker_secret),
            connected: false,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Login a mobile device directly on LAN -> receives its RelayLinkageBundle!
    let mobile_auth: AuthResponse = http
        .post(format!("{worker_base}/api/v1/auth/login"))
        .json(&LoginRequest {
            username: "admin".into(),
            password: "admin-password".into(),
            device_id: "iphone-16".into(),
            device_name: "iPhone".into(),
            platform: Platform::Ios,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let linkage = mobile_auth
        .relay_linkage
        .expect("worker issues relay linkage key when relay enabled");

    // Wait for worker to connect outbound to relay and sync linkage keys
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let health: serde_json::Value = http
            .get(format!("{relay_base}/_relay/health"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if health["worker_connected"] == true && health["linked_devices"].as_u64().unwrap_or(0) >= 2
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "worker did not publish to relay in time: {health}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }

    // 4. Unlinked client hitting relay MUST be rejected at the relay with 403 Forbidden!
    let unlinked = http
        .get(format!("{relay_base}/api/v1/info"))
        .send()
        .await
        .unwrap();
    assert_eq!(unlinked.status(), reqwest::StatusCode::FORBIDDEN);
    assert_eq!(unlinked.headers()["x-prism-relay-auth"], "required");

    // 5. Linked mobile client authenticates with relay using its linkage key HMAC challenge!
    let chal: serde_json::Value = http
        .get(format!("{relay_base}/_relay/challenge"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let nonce_hex = chal["nonce_hex"].as_str().unwrap();
    let nonce_bytes = hex::decode(nonce_hex).unwrap();
    let proof = sign_relay_challenge(&linkage.linkage_key, &nonce_bytes);

    let relay_auth: serde_json::Value = http
        .post(format!("{relay_base}/_relay/auth"))
        .json(&serde_json::json!({
            "key_id": linkage.key_id,
            "nonce_hex": nonce_hex,
            "proof_hex": hex::encode(proof),
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let relay_tok = relay_auth["relay_session_token"].as_str().unwrap();

    // Forwarded /api/v1/auth/me works transparently through prism-relay!
    let me: UserDto = http
        .get(format!("{relay_base}/api/v1/auth/me"))
        .header("X-Prism-Relay-Token", relay_tok)
        .bearer_auth(&mobile_auth.access_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(me.username, "admin");
    upload_through_relay(&http, &relay_base, relay_tok, &mobile_auth.access_token).await;

    // 6. Revoking mobile session removes its linkage key from relay -> relay rejects subsequent calls!
    http.post(format!("{relay_base}/api/v1/auth/logout"))
        .header("X-Prism-Relay-Token", relay_tok)
        .bearer_auth(&mobile_auth.access_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // The worker refuses the device at once. The relay follows at its next sync.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
    let after_revoke = loop {
        let response = http
            .get(format!("{relay_base}/api/v1/auth/me"))
            .header("X-Prism-Relay-Token", relay_tok)
            .bearer_auth(&mobile_auth.access_token)
            .send()
            .await
            .unwrap();
        assert!(
            !response.status().is_success(),
            "a signed-out device was served"
        );
        if response.status() == reqwest::StatusCode::FORBIDDEN
            || tokio::time::Instant::now() >= deadline
        {
            break response;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    assert_eq!(after_revoke.status(), reqwest::StatusCode::FORBIDDEN);
    assert_eq!(after_revoke.headers()["x-prism-relay-auth"], "required");

    worker.shutdown().await;
    relay.shutdown().await;
}
