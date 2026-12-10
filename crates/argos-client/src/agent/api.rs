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

/// Endereço base aceito: `https`, ou `http` só na própria máquina, sem usuário,
/// senha, consulta ou fragmento, com o caminho terminado em `suffix`. Volta com a
/// barra final, para os caminhos relativos entrarem depois dela.
fn checked_base(base: &str, suffix: &str) -> Result<Url, ApiError> {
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
        || !url.path().trim_end_matches('/').ends_with(suffix)
    {
        return Err(ApiError::network());
    }
    url.set_path(&format!("{}/", url.path().trim_end_matches('/')));
    Ok(url)
}

pub struct Api {
    client: reqwest::Client,
    base: Url,
    jwks: Url,
    /// Serviço de Evidências: `/evidence` na mesma origem da API (`INF-I2`), salvo
    /// troca explícita para desenvolvimento (SPEC-013, P-06).
    evidence: Url,
}
impl Api {
    pub fn new(base: &str) -> Result<Self, ApiError> {
        let url = checked_base(base, "/api/v1")?;
        let jwks = url
            .join("/.well-known/jwks.json")
            .map_err(|_| ApiError::network())?;
        let evidence = url.join("/evidence/").map_err(|_| ApiError::network())?;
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
            evidence,
        })
    }
    /// Troca o endereço do Serviço de Evidências, para desenvolvimento sem proxy. O
    /// caminho termina em `/evidence`, com as mesmas regras do endereço da API.
    pub fn with_evidence_base(mut self, base: &str) -> Result<Self, ApiError> {
        self.evidence = checked_base(base, "/evidence")?;
        Ok(self)
    }
    /// Endereço do Serviço de Evidências em uso.
    pub fn evidence_base(&self) -> &str {
        self.evidence.as_str()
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

impl Api {
    /// Saída voluntária da participação (`PT-PD-05`). `Ok` só com `200`; nos demais
    /// casos, o erro traz o código. O corpo da resposta não é lido.
    pub async fn leave(&self, token: &Secret, participation: uuid::Uuid) -> Result<(), ApiError> {
        let response = self
            .client
            .post(self.endpoint(&format!("participations/{participation}/leave"))?)
            .bearer_auth(token.expose())
            .send()
            .await
            .map_err(|_| ApiError::network())?;
        match response.status().as_u16() {
            200 => Ok(()),
            status => Err(ApiError::status(status)),
        }
    }
    /// Envia um print ao Serviço de Evidências. `Ok` com o código quando ele foi
    /// recebido (`201`) ou já estava gravado (`200`); nos demais casos, o erro traz o
    /// código e o `Retry-After`. O corpo da resposta não é lido.
    pub async fn upload_print(
        &self,
        proof: &Secret,
        id: uuid::Uuid,
        sha256: &str,
        jpeg: Vec<u8>,
    ) -> Result<u16, ApiError> {
        let response = self
            .client
            .post(
                self.evidence
                    .join(&id.to_string())
                    .map_err(|_| ApiError::network())?,
            )
            .timeout(Duration::from_secs(30))
            .bearer_auth(proof.expose())
            .header(reqwest::header::CONTENT_TYPE, "image/jpeg")
            .header("X-Argos-Sha256", sha256)
            .body(jpeg)
            .send()
            .await
            .map_err(|_| ApiError::network())?;
        let status = response.status().as_u16();
        if matches!(status, 200 | 201) {
            return Ok(status);
        }
        let delay = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .map(retry_after)
            .unwrap_or_default();
        Err(ApiError {
            status,
            retry_after: delay,
            rejected: Vec::new(),
        })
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
    fn the_evidence_service_lives_at_the_api_origin_unless_replaced() {
        let api = Api::new("https://argos.example/api/v1").unwrap();
        assert_eq!(api.evidence_base(), "https://argos.example/evidence/");
        let api = Api::new("http://127.0.0.1:8080/api/v1/").unwrap();
        assert_eq!(api.evidence_base(), "http://127.0.0.1:8080/evidence/");
        let api = api
            .with_evidence_base("http://localhost:8082/evidence")
            .unwrap();
        assert_eq!(api.evidence_base(), "http://localhost:8082/evidence/");
        for wrong in [
            "http://argos.example/evidence",
            "https://user:pass@argos.example/evidence",
            "https://argos.example/evidence?x=1",
            "https://argos.example/outro",
        ] {
            let api = Api::new("https://argos.example/api/v1").unwrap();
            assert!(api.with_evidence_base(wrong).is_err(), "{wrong}");
        }
    }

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
