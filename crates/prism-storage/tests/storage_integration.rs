use std::time::Duration;

use bytes::Bytes;
use prism_core::{PrismError, RelPath};
use prism_crypto::{
    decrypt_range_from_slice, map_plaintext_range_to_ciphertext, PrismCryptFileKey,
    PrismCryptHeader, PRISM_CRYPT_HEADER_LEN,
};
use prism_storage::{
    EncryptedS3Driver, LocalFsDriver, S3Config, S3Credentials, S3Driver, StorageDriver,
};

async fn check_competing_uploads(first: &dyn StorageDriver, second: &dyn StorageDriver) {
    let path = RelPath::parse("race/movie.mp4").unwrap();
    let pending = second.begin_upload(&path).await.unwrap();
    let replacement = Bytes::from_static(b"unwanted");
    let receipt = second
        .write_upload_part(&pending, 1, 0, replacement.clone())
        .await
        .unwrap();
    let original = Bytes::from_static(b"original");
    first.put_bytes(&path, original.clone()).await.unwrap();
    let result = second.complete_upload(&pending, vec![receipt]).await;
    assert_eq!(first.read_range(&path, 0..8).await.unwrap(), original);
    assert!(matches!(result, Err(PrismError::Conflict(_))), "{result:?}");
    second.abort_upload(&pending).await.unwrap();
    let result = second.put_bytes(&path, replacement).await;
    assert!(matches!(result, Err(PrismError::Conflict(_))), "{result:?}");
    assert_eq!(first.read_range(&path, 0..8).await.unwrap(), original);
    first.delete(&path).await.unwrap();
}

#[tokio::test]
async fn a_disconnected_root_is_not_an_empty_folder() {
    let disk = tempfile::tempdir().unwrap();
    let folder = disk.path().join("library");
    std::fs::create_dir(&folder).unwrap();
    let driver = LocalFsDriver::new(&folder).unwrap();
    let root = RelPath::root();
    assert!(driver.list_prefix(&root).await.unwrap().is_empty());
    std::fs::remove_dir(&folder).unwrap();
    assert!(driver.list_prefix(&root).await.is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(disk.path(), &folder).unwrap();
        assert!(driver.list_prefix(&root).await.is_err());
        std::fs::remove_file(&folder).unwrap();
    }
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("song.mp3"), b"song").unwrap();
    let staging = RelPath::parse(".prism-tmp/parts").unwrap();
    std::fs::create_dir_all(folder.join(staging.as_str())).unwrap();
    std::fs::write(folder.join(".prism-tmp/parts/upload.mp3"), b"part").unwrap();
    assert!(driver.list_prefix(&staging).await.unwrap().is_empty());
    assert_eq!(driver.list_prefix(&root).await.unwrap().len(), 1);
}

#[tokio::test]
async fn local_uploads_do_not_replace_a_competing_writer() {
    let dir = tempfile::tempdir().unwrap();
    let first = LocalFsDriver::new(dir.path()).unwrap();
    let second = LocalFsDriver::new(dir.path()).unwrap();
    check_competing_uploads(&first, &second).await;
    assert_eq!(
        std::fs::read_dir(dir.path().join(".prism-tmp"))
            .unwrap()
            .count(),
        0
    );
}

#[cfg(unix)]
#[tokio::test]
async fn local_staging_cannot_redirect_writes_or_publish_private_files() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let driver = LocalFsDriver::new(root.path()).unwrap();
    let path = RelPath::parse("movie.mp4").unwrap();
    let staging = root.path().join(".prism-tmp");
    std::os::unix::fs::symlink(outside.path(), &staging).unwrap();
    assert!(driver.begin_upload(&path).await.is_err());
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    std::fs::remove_file(staging).unwrap();
    let private = RelPath::parse(".prism-tmp/movie.mp4").unwrap();
    assert!(driver.begin_upload(&private).await.is_err());
    let handle = driver.begin_upload(&path).await.unwrap();
    let original = outside.path().join("original");
    std::fs::write(&original, b"original").unwrap();
    std::fs::remove_file(&handle.backend_handle).unwrap();
    std::os::unix::fs::symlink(&original, &handle.backend_handle).unwrap();
    assert!(driver
        .write_upload_part(&handle, 1, 0, Bytes::from_static(b"unwanted"))
        .await
        .is_err());
    assert!(driver.complete_upload(&handle, vec![]).await.is_err());
    assert_eq!(std::fs::read(original).unwrap(), b"original");
    assert!(!root.path().join("movie.mp4").exists());
}

#[tokio::test]
async fn local_recovery_requires_a_consumed_stage_and_matching_regular_file() {
    let root = tempfile::tempdir().unwrap();
    let driver = LocalFsDriver::new(root.path()).unwrap();
    let path = RelPath::parse("film.mp4").unwrap();
    let handle = driver.begin_upload(&path).await.unwrap();
    let target = root.path().join("film.mp4");
    let stage = std::path::Path::new(&handle.backend_handle);
    std::fs::write(stage, b"original").unwrap();
    let verified = driver.verify_staged(&handle, 8, None).await.unwrap();
    let digest = verified.digest();
    let recover = || driver.published_upload(&handle, 8, digest);
    std::fs::write(&target, b"original").unwrap();
    assert!(recover().await.unwrap().is_none());
    assert!(matches!(
        verified.publish().await,
        Err(PrismError::Conflict(_))
    ));
    assert!(recover().await.unwrap().is_none());
    std::fs::remove_file(&target).unwrap();
    let verified = driver.verify_staged(&handle, 8, None).await.unwrap();
    std::fs::rename(stage, root.path().join("old")).unwrap();
    std::fs::write(stage, b"replaced").unwrap();
    assert!(matches!(
        verified.publish().await,
        Err(PrismError::Conflict(_))
    ));
    assert!(!target.exists());
    assert!(driver
        .verify_staged(&handle, 8, Some(digest))
        .await
        .is_err());
    driver.abort_upload(&handle).await.unwrap();
    assert!(recover().await.unwrap().is_none());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.path().join("old"), &target).unwrap();
        assert!(recover().await.unwrap().is_none());
        std::fs::remove_file(&target).unwrap();
        std::fs::hard_link(root.path().join("old"), &target).unwrap();
        assert!(recover().await.unwrap().is_none());
        std::fs::remove_file(&target).unwrap();
    }
    std::fs::rename(root.path().join("old"), &target).unwrap();
    assert_eq!(recover().await.unwrap().unwrap().relative_path, path);
    std::fs::write(&target, b"replaced").unwrap();
    assert!(recover().await.unwrap().is_none());
    assert_eq!(std::fs::read(target).unwrap(), b"replaced");
}

#[tokio::test]
async fn local_fs_driver_conformance_and_symlink_jail() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), b"top-secret").unwrap();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            dir.path().join("escape.txt"),
        )
        .unwrap();
    }

    let driver = LocalFsDriver::new(dir.path()).unwrap();

    // Symlink escaping root must be blocked!
    #[cfg(unix)]
    {
        let escape = RelPath::parse("escape.txt").unwrap();
        assert!(driver.stat(&escape).await.is_err());
        assert!(driver.read_range(&escape, 0..4).await.is_err());
    }

    // Resumable staged upload + atomic commit + range read + list
    let rel = RelPath::parse("Movies/Big Buck Bunny (2008)/movie.mp4").unwrap();
    let handle = driver.begin_upload(&rel).await.unwrap();
    let p1 = driver
        .write_upload_part(&handle, 1, 0, Bytes::from_static(b"0123456789"))
        .await
        .unwrap();
    let p2 = driver
        .write_upload_part(&handle, 2, 10, Bytes::from_static(b"abcdefghij"))
        .await
        .unwrap();
    let meta = driver.complete_upload(&handle, vec![p1, p2]).await.unwrap();
    assert_eq!(meta.size_bytes, 20);

    let slice = driver.read_range(&rel, 5..15).await.unwrap();
    assert_eq!(&slice[..], b"56789abcde");

    let listed = driver.list_prefix(&RelPath::root()).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].relative_path, rel);

    driver.delete(&rel).await.unwrap();
    assert!(driver.stat(&rel).await.is_err());
}

#[tokio::test]
async fn minio_s3_multi_prefix_encrypted_direct_streaming_and_multipart() {
    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        return;
    };
    let bucket = format!("prism-test-{}", prism_core::new_id());
    let creds = S3Credentials {
        access_key_id: std::env::var("PRISM_TEST_MINIO_ACCESS_KEY")
            .unwrap_or_else(|_| "minioadmin".into()),
        secret_access_key: std::env::var("PRISM_TEST_MINIO_SECRET_KEY")
            .unwrap_or_else(|_| "minioadmin".into()),
    };

    // Two sources on different prefixes of the SAME bucket, plus a third sharing the exact same prefix!
    let movies_s3 = S3Driver::new(S3Config {
        endpoint_url: Some(endpoint.clone()),
        presign_public_endpoint_url: None,
        region: "us-east-1".into(),
        bucket: bucket.clone(),
        root_prefix: RelPath::parse("movies").unwrap(),
        path_style: true,
        credentials: creds.clone(),
    });
    let movies_s3_mirror = S3Driver::new(S3Config {
        endpoint_url: Some(endpoint.clone()),
        presign_public_endpoint_url: None,
        region: "us-east-1".into(),
        bucket: bucket.clone(),
        root_prefix: RelPath::parse("movies").unwrap(),
        path_style: true,
        credentials: creds.clone(),
    });
    let tv_s3 = S3Driver::new(S3Config {
        endpoint_url: Some(endpoint.clone()),
        presign_public_endpoint_url: None,
        region: "us-east-1".into(),
        bucket: bucket.clone(),
        root_prefix: RelPath::parse("tv").unwrap(),
        path_style: true,
        credentials: creds.clone(),
    });

    movies_s3.ensure_bucket().await.unwrap();
    check_competing_uploads(&movies_s3, &movies_s3_mirror).await;

    // 1. Encrypt & upload a multi-chunk file into `movies/` with a unique per-file key
    let enc_movies = EncryptedS3Driver::new(movies_s3.clone());
    let file_key = PrismCryptFileKey::generate(65_536).unwrap();
    let plaintext: Vec<u8> = (0..220_000).map(|i| ((i * 17 + 13) % 251) as u8).collect();
    let obj_key = RelPath::parse("0195-object.prismenc").unwrap();
    let meta = enc_movies
        .put_encrypted_bytes(&obj_key, &file_key, &plaintext)
        .await
        .unwrap();

    // Verify S3 stored ciphertext (NOT plaintext!)
    let raw_s3_bytes = movies_s3.read_range(&obj_key, 0..1024).await.unwrap();
    assert_eq!(&raw_s3_bytes[0..8], b"PRSMENC1");
    assert_ne!(&raw_s3_bytes[64..128], &plaintext[0..64]);

    // Prefix isolation: tv_s3 sees 0 objects, movies_s3 & movies_s3_mirror both see 1 object!
    assert!(tv_s3
        .list_prefix(&RelPath::root())
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        movies_s3.list_prefix(&RelPath::root()).await.unwrap().len(),
        1
    );
    assert_eq!(
        movies_s3_mirror
            .list_prefix(&RelPath::root())
            .await
            .unwrap()
            .len(),
        1
    );

    // 2. Worker-side O(1) random-access range decryption
    let mid_range = 70_000u64..140_500u64;
    let dec_mid = enc_movies
        .read_decrypted_range(&obj_key, &file_key, meta.size_bytes, mid_range.clone())
        .await
        .unwrap();
    assert_eq!(&dec_mid[..], &plaintext[70_000..140_500]);

    // 3. Client-side DIRECT S3 Presigned GET + AES-256-GCM range decryption (zero worker proxy!)
    let presigned = enc_movies
        .presign_direct_encrypted(
            prism_core::new_id(),
            &obj_key,
            &file_key,
            meta.size_bytes,
            chrono::Utc::now() + Duration::from_secs(300),
        )
        .await
        .unwrap();

    let http = reqwest::Client::new();
    // Client fetches 64-byte header directly from MinIO
    let hdr_bytes = http
        .get(presigned.url.clone())
        .header("Range", format!("bytes=0-{}", PRISM_CRYPT_HEADER_LEN - 1))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let header = PrismCryptHeader::parse_and_verify(&hdr_bytes, &file_key.key).unwrap();

    // Client seeks straight to [125_000..210_000) directly against MinIO!
    let seek_plan = map_plaintext_range_to_ciphertext(
        125_000..210_000,
        presigned.chunk_size_bytes,
        presigned.ciphertext_size_bytes,
    )
    .unwrap();
    let ct_resp = http
        .get(presigned.url.clone())
        .header(
            "Range",
            format!(
                "bytes={}-{}",
                seek_plan.ciphertext_range.start,
                seek_plan.ciphertext_range.end - 1
            ),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let client_decrypted =
        decrypt_range_from_slice(&file_key, &header, &seek_plan, &ct_resp).unwrap();
    assert_eq!(&client_decrypted[..], &plaintext[125_000..210_000]);

    // 4. Presigned Multipart Upload directly from client -> MinIO (>5 MiB part 1 + small part 2)
    let mp_key = RelPath::parse("multipart-upload.bin").unwrap();
    let handle = tv_s3.begin_upload(&mp_key).await.unwrap();
    let p1_url = tv_s3
        .presign_put_part(&handle, 1, Duration::from_secs(300))
        .await
        .unwrap()
        .unwrap();
    let p2_url = tv_s3
        .presign_put_part(&handle, 2, Duration::from_secs(300))
        .await
        .unwrap()
        .unwrap();
    let mut legacy = handle.clone();
    legacy.backend_handle = p1_url
        .query_pairs()
        .find(|(key, _)| key == "uploadId")
        .unwrap()
        .1
        .into_owned();
    assert_ne!(legacy.backend_handle, handle.backend_handle);
    assert!(!p1_url.as_str().contains(&handle.upload_id));

    let part1_data = vec![0xAAu8; 5 * 1024 * 1024];
    let part2_data = vec![0xBBu8; 1024];
    let r1 = http
        .put(p1_url)
        .body(part1_data.clone())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let etag1 = r1
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .trim_matches('"')
        .to_string();

    let r2 = http
        .put(p2_url)
        .body(part2_data.clone())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let etag2 = r2
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .trim_matches('"')
        .to_string();

    let stored = tv_s3.list_upload_parts(&handle).await.unwrap();
    assert_eq!(stored.len(), 2);
    assert_eq!(tv_s3.list_upload_parts(&legacy).await.unwrap().len(), 2);
    for (part, number, size, etag) in [
        (&stored[0], 1, part1_data.len(), &etag1),
        (&stored[1], 2, part2_data.len(), &etag2),
    ] {
        assert_eq!(part.part_number, number);
        assert_eq!(part.size_bytes, size as u64);
        assert_eq!(part.etag.trim_matches('"'), etag);
    }
    let mp_meta = tv_s3
        .complete_upload(
            &handle,
            vec![
                prism_storage::PartReceipt {
                    part_number: 1,
                    etag: etag1,
                    size_bytes: part1_data.len() as u64,
                },
                prism_storage::PartReceipt {
                    part_number: 2,
                    etag: etag2,
                    size_bytes: part2_data.len() as u64,
                },
            ],
        )
        .await
        .unwrap();
    assert_eq!(
        mp_meta.size_bytes,
        (part1_data.len() + part2_data.len()) as u64
    );
    let published = tv_s3.stat(&mp_key).await.unwrap();
    assert_eq!(published.size_bytes, mp_meta.size_bytes);
    assert_eq!(published.etag_or_mtime, mp_meta.etag_or_mtime);
    let recovered = tv_s3
        .published_upload(&handle, mp_meta.size_bytes)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recovered.etag_or_mtime, published.etag_or_mtime);
    assert!(matches!(
        tv_s3
            .published_upload(&handle, mp_meta.size_bytes + 1)
            .await,
        Err(PrismError::Conflict(_))
    ));
    assert!(tv_s3
        .published_upload(&legacy, mp_meta.size_bytes)
        .await
        .unwrap()
        .is_none());

    // Cleanup objects
    movies_s3.delete(&obj_key).await.unwrap();
    tv_s3.delete(&mp_key).await.unwrap();
}
