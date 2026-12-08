use super::Secret;
use argos_common::{
    ClientEvent, EnrollmentRequest, EnrollmentResponse, HeartbeatRequest, HeartbeatResponse, Jwks,
};
use serde::de::DeserializeOwned;
use serde_json::json;
use std::time::{Duration, SystemTime};
use url::{Host, Url};

#[derive(Debug, Clone, thiserror::Error)]
#[error("API indisponível ou resposta recusada (HTTP {status})")]
pub struct ApiError {
    pub status: u16,
    pub retry_after: Duration,
    /// Índices do lote recusados individualmente num 422 (`errors[].field = events[i]…`).
    pub rejected: Vec<usize>,
}
impl ApiError {
    fn status(status: u16) -> Self {
        Self {
            status,
            retry_after: Duration::ZERO,
            rejected: Vec::new(),
        }
    }
    fn network() -> Self {
        Self::status(0)
    }
}

/// Lê só os índices; mensagens e demais campos do corpo de erro não são guardados.
fn rejected_indexes(body: &[u8]) -> Vec<usize> {
    #[derive(serde::Deserialize)]
    struct Problem {
        #[serde(default)]
        errors: Vec<FieldError>,
    }
    #[derive(serde::Deserialize)]
    struct FieldError {
        field: String,
    }
    let Ok(problem) = serde_json::from_slice::<Problem>(body) else {
        return Vec::new();
    };
    let mut indexes: Vec<usize> = problem
        .errors
        .iter()
        .filter_map(|error| {
            let (index, _) = error.field.strip_prefix("events[")?.split_once(']')?;
            index.parse().ok()
        })
        .collect();
    indexes.sort_unstable();
    indexes.dedup();
    indexes
}

pub struct Api {
    client: reqwest::Client,
    base: Url,
    jwks: Url,
}
impl Api {
    pub fn new(base: &str) -> Result<Self, ApiError> {
        let mut url = Url::parse(base).map_err(|_| ApiError::network())?;
        let local = match url.host() {
            Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        };
        if !(url.scheme() == "https" || url.scheme() == "http" && local)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.path().trim_end_matches('/').ends_with("/api/v1")
        {
            return Err(ApiError::network());
        }
        url.set_path(&format!("{}/", url.path().trim_end_matches('/')));
        let jwks = url
            .join("/.well-known/jwks.json")
            .map_err(|_| ApiError::network())?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| ApiError::network())?;
        Ok(Self {
            client,
            base: url,
            jwks,
        })
    }
    pub fn origin(&self) -> &str {
        self.base.as_str()
    }
    fn endpoint(&self, path: &str) -> Result<Url, ApiError> {
        self.base.join(path).map_err(|_| ApiError::network())
    }
    async fn read<T: DeserializeOwned>(
        &self,
        mut response: reqwest::Response,
        expected: u16,
    ) -> Result<T, ApiError> {
        let status = response.status().as_u16();
        if status != expected {
            let delay = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .map(retry_after)
                .unwrap_or_default();
            let rejected = if status == 422 {
                Self::body(&mut response, 64 * 1024)
                    .await
                    .map(|body| rejected_indexes(&body))
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            return Err(ApiError {
                status,
                retry_after: delay,
                rejected,
            });
        }
        let bytes = Self::body(&mut response, 4 * 1024 * 1024).await?;
        serde_json::from_slice(&bytes).map_err(|_| ApiError::status(502))
    }
    async fn body(response: &mut reqwest::Response, limit: usize) -> Result<Vec<u8>, ApiError> {
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| ApiError::network())? {
            if bytes.len() + chunk.len() > limit {
                return Err(ApiError::status(502));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
    pub async fn enroll(
        &self,
        token: &Secret,
        input: &EnrollmentRequest,
    ) -> Result<EnrollmentResponse, ApiError> {
        let response = self
            .client
            .post(self.endpoint("enrollments")?)
            .bearer_auth(token.expose())
            .json(input)
            .send()
            .await
            .map_err(|_| ApiError::network())?;
        self.read(response, 201).await
    }
    pub async fn heartbeat(
        &self,
        token: &Secret,
        id: uuid::Uuid,
        input: &HeartbeatRequest,
    ) -> Result<HeartbeatResponse, ApiError> {
        let response = self
            .client
            .post(self.endpoint(&format!("connections/{id}/heartbeat"))?)
            .timeout(Duration::from_secs(3))
            .bearer_auth(token.expose())
            .json(input)
            .send()
            .await
            .map_err(|_| ApiError::network())?;
        self.read(response, 200).await
    }
    pub async fn jwks(&self) -> Result<Jwks, ApiError> {
        let response = self
            .client
            .get(self.jwks.clone())
            .timeout(Duration::from_secs(3))
            .send()
            .await
            .map_err(|_| ApiError::network())?;
        self.read(response, 200).await
    }
    pub async fn send_events(
        &self,
        token: &Secret,
        id: uuid::Uuid,
        events: &[ClientEvent],
    ) -> Result<(), ApiError> {
        let response = self
            .client
            .post(self.endpoint(&format!("connections/{id}/events"))?)
            .bearer_auth(token.expose())
            .json(&json!({"events":events}))
            .send()
            .await
            .map_err(|_| ApiError::network())?;
        #[derive(serde::Deserialize)]
        struct Accepted {
            accepted: usize,
            received_at: chrono::DateTime<chrono::Utc>,
        }
        let accepted: Accepted = self.read(response, 202).await?;
        let _ = accepted.received_at;
        if accepted.accepted != events.len() {
            return Err(ApiError::status(502));
        }
        Ok(())
    }
}

pub fn retry_after(value: &str) -> Duration {
    value
        .trim()
        .parse::<u64>()
        .map(Duration::from_secs)
        .unwrap_or_else(|_| {
            httpdate::parse_http_date(value)
                .ok()
                .and_then(|at| at.duration_since(SystemTime::now()).ok())
                .unwrap_or_default()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_indexes_come_only_from_event_field_errors() {
        let body = br#"{"status":422,"errors":[
            {"field":"events[3].occurred_at","message":"x"},
            {"field":"events[0].occurred_at","message":"x"},
            {"field":"events[3].occurred_at","message":"x"},
            {"field":"code","message":"x"},
            {"field":"events[x].occurred_at","message":"x"}]}"#;
        assert_eq!(rejected_indexes(body), vec![0, 3]);
        assert!(rejected_indexes(b"{}").is_empty());
        assert!(rejected_indexes(b"not json").is_empty());
    }
}
