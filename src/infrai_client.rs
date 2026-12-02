use reqwest::{header::RETRY_AFTER, Client, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use thiserror::Error;

const MAX_ATTEMPTS: usize = 4;

#[derive(Clone)]
pub struct InfraiClient {
    http: Client,
    base_url: Url,
    api_key: String,
}

#[derive(Debug, Error)]
pub enum InfraiError {
    #[error("Infrai rejected the request ({status}): {code}: {message}")]
    Rejected {
        status: u16,
        code: String,
        message: String,
    },
    #[error("Infrai transport error: {0}")]
    Transport(#[from] reqwest::Error),
    #[error("Infrai response was not a valid envelope: {0}")]
    Envelope(String),
    #[error("invalid API base URL: {0}")]
    BaseUrl(#[from] url::ParseError),
}

#[derive(Debug, Deserialize)]
struct Envelope<T> {
    ok: bool,
    data: Option<T>,
    error: Option<ApiErrorBody>,
    #[allow(dead_code)]
    metadata: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct ApiErrorBody {
    code: String,
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TokenData {
    token: String,
}

#[derive(Debug, Deserialize)]
struct PresignData {
    url: String,
}

impl InfraiClient {
    pub fn new(api_key: String, base_url: &str) -> Result<Self, InfraiError> {
        Ok(Self {
            http: Client::builder().timeout(Duration::from_secs(20)).build()?,
            base_url: Url::parse(base_url)?,
            api_key,
        })
    }

    pub async fn create_bucket(&self, name: &str) -> Result<(), InfraiError> {
        self.post::<Value, _>("/v1/storage/bucket/create", &[], &json!({"name": name}))
            .await?;
        Ok(())
    }

    pub async fn create_room(&self, name: &str) -> Result<(), InfraiError> {
        self.post::<Value, _>(
            "/v1/rtc/room/create",
            &[],
            &json!({
                "name": name,
                "max_participants": 4,
                "empty_timeout_s": 300,
                "region": "auto"
            }),
        )
        .await?;
        Ok(())
    }

    pub async fn issue_room_token(
        &self,
        room: &str,
        identity: &str,
        display_name: &str,
        ttl_s: u32,
    ) -> Result<String, InfraiError> {
        let data: TokenData = self
            .post(
                "/v1/rtc/token/issue",
                &[],
                &json!({
                    "room": room,
                    "identity": identity,
                    "display_name": display_name,
                    "ttl_s": ttl_s,
                    "can_publish": true,
                    "can_subscribe": true
                }),
            )
            .await?;
        Ok(data.token)
    }

    pub async fn presign_recording(
        &self,
        bucket: &str,
        key: &str,
        content_type: &str,
        max_bytes: u64,
        expires_seconds: u32,
        idempotency_key: &str,
    ) -> Result<String, InfraiError> {
        // infrai.storage.object.presign keeps the bucket and object key in URL path segments.
        let data: PresignData = self
            .post(
                "/v1/storage/object/presign/{bucket}/{key}",
                &[bucket, key],
                &json!({
                    "op": "put",
                    "expires_seconds": expires_seconds,
                    "content_type": content_type,
                    "max_bytes": max_bytes,
                    "idempotency_key": idempotency_key
                }),
            )
            .await?;
        Ok(data.url)
    }

    async fn post<T: DeserializeOwned, B: Serialize>(
        &self,
        path: &str,
        trailing_segments: &[&str],
        body: &B,
    ) -> Result<T, InfraiError> {
        let mut url = self.base_url.join(path)?;
        if !trailing_segments.is_empty() {
            let mut segments = url
                .path_segments_mut()
                .map_err(|_| InfraiError::Envelope("base URL cannot hold path segments".into()))?;
            for _ in trailing_segments {
                segments.pop();
            }
            segments.extend(trailing_segments.iter().copied());
        }

        for attempt in 0..MAX_ATTEMPTS {
            let response = self
                .http
                .request(reqwest::Method::POST, url.clone())
                .bearer_auth(&self.api_key)
                .json(body)
                .send()
                .await?;
            let status = response.status();
            let retry_after = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok());
            let bytes = response.bytes().await?;
            let envelope: Envelope<T> = serde_json::from_slice(&bytes)
                .map_err(|error| InfraiError::Envelope(error.to_string()))?;

            if status == StatusCode::TOO_MANY_REQUESTS && attempt + 1 < MAX_ATTEMPTS {
                let delay = retry_after.unwrap_or(1_u64 << attempt);
                tokio::time::sleep(Duration::from_secs(delay)).await;
                continue;
            }
            if !envelope.ok {
                let error = envelope.error.ok_or_else(|| {
                    InfraiError::Envelope("unsuccessful envelope omitted error".into())
                })?;
                return Err(InfraiError::Rejected {
                    status: status.as_u16(),
                    code: error.code,
                    message: error.message.unwrap_or_else(|| "request rejected".into()),
                });
            }
            return envelope
                .data
                .ok_or_else(|| InfraiError::Envelope("successful envelope omitted data".into()));
        }
        unreachable!("retry loop returns on its final attempt")
    }
}
