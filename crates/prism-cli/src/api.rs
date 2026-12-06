//! Thin admin commands against a running worker: `status`, `jobs`, `rescan`.

use anyhow::{anyhow, bail, Context, Result};
use prism_core::Platform;
use prism_protocol::{ActivityDto, AuthResponse, JobDto, LoginRequest, ServerInfoResponse, SourceDto};
use serde::de::DeserializeOwned;

pub struct Client {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl Client {
    /// Uses `token` when given, else signs in with `username` / `password`.
    pub async fn connect(
        base: &str,
        token: Option<&str>,
        username: Option<&str>,
        password: Option<&str>,
    ) -> Result<Self> {
        let http = reqwest::Client::new();
        let base = base.trim_end_matches('/').to_string();
        let token = match (token.filter(|t| !t.is_empty()), username, password) {
            (Some(t), _, _) => t.to_string(),
            (None, Some(u), Some(p)) => {
                let resp = http
                    .post(format!("{base}/api/v1/auth/login"))
                    .json(&LoginRequest {
                        username: u.to_string(),
                        password: p.to_string(),
                        device_id: "prism-cli".into(),
                        device_name: "prism-cli".into(),
                        platform: Platform::Desktop,
                    })
                    .send()
                    .await
                    .with_context(|| format!("couldn't reach {base}"))?;
                if !resp.status().is_success() {
                    bail!("sign-in failed ({})", resp.status());
                }
                resp.json::<AuthResponse>().await?.access_token
            }
            _ => bail!("pass --token (or PRISM_TOKEN), or --username and --password"),
        };
        Ok(Self { http, base, token })
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let resp = self
            .http
            .get(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .send()
            .await
            .with_context(|| format!("couldn't reach {}", self.base))?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(anyhow!("GET {path} failed ({status}): {body}"));
        }
        Ok(resp.json().await?)
    }

    pub async fn info(&self) -> Result<ServerInfoResponse> {
        self.get("/api/v1/info").await
    }

    pub async fn activity(&self) -> Result<ActivityDto> {
        self.get("/api/v1/admin/activity").await
    }

    pub async fn jobs(&self) -> Result<Vec<JobDto>> {
        self.get("/api/v1/admin/jobs").await
    }

    pub async fn sources(&self) -> Result<Vec<SourceDto>> {
        self.get("/api/v1/admin/sources").await
    }

    pub async fn scan_source(&self, id: uuid::Uuid) -> Result<()> {
        let path = format!("/api/v1/admin/sources/{id}/scan");
        let resp = self
            .http
            .post(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .json(&serde_json::json!({}))
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            bail!("POST {path} failed ({status}): {body}");
        }
        Ok(())
    }
}
