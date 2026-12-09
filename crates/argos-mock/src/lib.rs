//! Somente teste/desenvolvimento. Chaves e identidade abaixo são fixtures sintéticas públicas.
use argos_common::*;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Accept,
    RateLimit,
    Unavailable,
    MalformedConfirmation,
}
pub struct Control {
    pub session_status: SessionStatus,
    pub participation_status: ParticipationStatus,
    pub deadline: chrono::DateTime<chrono::Utc>,
    pub version: i32,
    pub items: Value,
    pub bad_signature: bool,
    pub mode: Mode,
    pub event_requests: Vec<Vec<ClientEvent>>,
    pub accepted: Vec<ClientEvent>,
    pub heartbeats: Vec<HeartbeatRequest>,
    pub deliveries: Vec<(i64, String)>,
    pub heartbeat_status: Option<u16>,
    /// Conexão devolvida pelo ingresso; trocar simula o pedido em outra conexão.
    pub connection: Uuid,
    /// Resposta forçada para o lote de eventos (400, 403, 404, 409…), sem aceitar nada.
    pub event_status: Option<u16>,
    /// Fim da conexão: eventos ocorridos depois são recusados com 422 e os índices,
    /// como na API (RNF-24), e nada do lote é aceito.
    pub connection_ended_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Token da prova entregue no heartbeat; trocar simula a renovação.
    pub proof_token: String,
    /// Prints gravados pela rota do Serviço de Evidências.
    pub prints: Vec<ReceivedPrint>,
    /// Pedidos de envio de print recebidos, inclusive os recusados.
    pub print_requests: usize,
    /// Resposta forçada para o envio de print (401, 409, 422, 429, 503…), sem gravar.
    pub print_status: Option<u16>,
    /// Grava o print e responde 503, como se a resposta se perdesse: o cliente
    /// reenvia e recebe 200.
    pub print_lost_response: bool,
    /// Saídas aceitas (`PT-PD-05`): quantos eventos já tinham sido aceitos em cada uma.
    pub leaves: Vec<usize>,
    /// Resposta forçada para a saída (401, 503…), sem encerrar nada.
    pub leave_status: Option<u16>,
    /// Quanto o horário do servidor no heartbeat fica à frente do relógio do computador.
    pub server_time_offset: chrono::Duration,
}
/// Print recebido pelo mock. Só id, hash e tamanho; a imagem não é guardada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedPrint {
    pub id: Uuid,
    pub sha256: String,
    pub size: usize,
}
/// Limite do Serviço de Evidências, em bytes (argos-evidence, SPEC-001, P-01).
const PRINT_LIMIT: usize = 2_000_000;
#[derive(Clone)]
pub struct Mock {
    pub control: Arc<Mutex<Control>>,
    key: Arc<SigningKey>,
}
impl Mock {
    pub fn new() -> Result<Self, String> {
        // Fixture pública, não reutilizar fora deste mock.
        let key = SigningKey::from_slice(&[1; 32]).map_err(|_| "fixture ES256 inválida")?;
        Ok(Self {
            key: Arc::new(key),
            control: Arc::new(Mutex::new(Control {
                session_status: SessionStatus::Created,
                participation_status: ParticipationStatus::Pending,
                deadline: (SystemTime::now() + Duration::from_secs(3600)).into(),
                version: 1,
                // Um item por tipo de regra, para os cenários do provocador (T11, T18 e T31).
                items: json!([
                    {"id":"10000000-0000-4000-8000-000000000001","name":"Synthetic AI","category":"program","source":"catalog","rules":{"process_names":["synthetic-ai.exe"],"domains":["synthetic.invalid"]}},
                    {"id":"10000000-0000-4000-8000-000000000002","name":"Synthetic Renamed","category":"program","source":"catalog","rules":{"original_names":["ping.exe"]}},
                    {"id":"10000000-0000-4000-8000-000000000003","name":"Synthetic CLI","category":"program","source":"catalog","rules":{"command_line_contains":["@synthetic/cli"]}},
                    {"id":"10000000-0000-4000-8000-000000000004","name":"Synthetic Term","category":"site","source":"catalog","rules":{"urls":["/synthetic-term"]}},
                    {"id":"10000000-0000-4000-8000-000000000005","name":"Synthetic Extension","category":"extension","source":"catalog","rules":{"extension_ids":["aaaabbbbccccddddeeeeffffgggghhhh","Synthetic.assistant"]}}
                ]),
                bad_signature: false,
                mode: Mode::Accept,
                event_requests: Vec::new(),
                accepted: Vec::new(),
                heartbeats: Vec::new(),
                deliveries: Vec::new(),
                heartbeat_status: None,
                connection: Uuid::from_u128(200),
                event_status: None,
                connection_ended_at: None,
                proof_token: "public-synthetic-proof-fixture".into(),
                prints: Vec::new(),
                print_requests: 0,
                print_status: None,
                print_lost_response: false,
                leaves: Vec::new(),
                leave_status: None,
                server_time_offset: chrono::Duration::zero(),
            })),
        })
    }
    pub fn router(self) -> Router {
        Router::new()
            .route("/health", get(|| async { "ok" }))
            .route("/api/v1/enrollments", post(enroll))
            .route("/api/v1/connections/{id}/heartbeat", post(heartbeat))
            .route("/api/v1/connections/{id}/events", post(events))
            .route("/api/v1/participations/{id}/leave", post(leave))
            .route("/.well-known/jwks.json", get(jwks))
            .route("/evidence/{id}", post(evidence))
            .with_state(self)
    }
    pub fn public_keys(&self) -> Result<Jwks, String> {
        let point = self.key.verifying_key().to_sec1_point(false);
        Ok(Jwks {
            keys: vec![Jwk {
                kid: "synthetic-key".into(),
                kty: "EC".into(),
                crv: "P-256".into(),
                alg: "ES256".into(),
                key_use: "sig".into(),
                x: URL_SAFE_NO_PAD.encode(point.x().ok_or("fixture x ausente")?),
                y: URL_SAFE_NO_PAD.encode(point.y().ok_or("fixture y ausente")?),
            }],
        })
    }
    pub fn sign(&self, version: i32, items: Value) -> Result<SignedBlacklist, String> {
        let canonical = canonical_json(&json!({"version":version,"items":items}))
            .map_err(|_| "fixture JSON inválida")?;
        let signature: Signature = self.key.sign(canonical.as_bytes());
        Ok(SignedBlacklist {
            version,
            items,
            kid: "synthetic-key".into(),
            signature: URL_SAFE_NO_PAD.encode(signature.to_bytes()),
        })
    }
}
fn authenticated(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("Bearer "))
}
async fn enroll(
    State(mock): State<Mock>,
    headers: HeaderMap,
    Json(input): Json<EnrollmentRequest>,
) -> Response {
    if !authenticated(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if input.code != "K7M2QX" {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"errors":[{"field":"code","message":"Código de ingresso inválido."}]})),
        )
            .into_response();
    }
    let Ok(control) = mock.control.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    (
        StatusCode::CREATED,
        Json(EnrollmentResponse {
            participation_id: Uuid::from_u128(100),
            connection_id: control.connection,
            status: control.participation_status,
        }),
    )
        .into_response()
}
async fn jwks(State(mock): State<Mock>) -> Response {
    match mock.public_keys() {
        Ok(keys) => Json(keys).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
async fn heartbeat(
    State(mock): State<Mock>,
    headers: HeaderMap,
    Json(input): Json<HeartbeatRequest>,
) -> Response {
    if !authenticated(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(mut control) = mock.control.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if let Some(status) = control.heartbeat_status {
        return StatusCode::from_u16(status)
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
            .into_response();
    }
    control.heartbeats.push(input.clone());
    let authorized = control.session_status == SessionStatus::InProgress
        && control.participation_status == ParticipationStatus::Approved;
    let mut response = HeartbeatResponse {
        session_status: control.session_status,
        participation_status: control.participation_status,
        server_time: chrono::DateTime::<chrono::Utc>::from(SystemTime::now())
            + control.server_time_offset,
        deadline: control.deadline,
        blacklist_version: control.version,
        blacklist: None,
        proof_token: None,
        hmac_key: None,
    };
    if authorized {
        response.proof_token = Some(control.proof_token.clone());
        if !input.has_credentials {
            let key = STANDARD.encode(Sha256::digest(
                format!("synthetic-delivery-{}", control.deliveries.len()).as_bytes(),
            ));
            control
                .deliveries
                .push((input.last_sequence + 1, key.clone()));
            response.hmac_key = Some(key);
        }
        if input.blacklist_version != control.version {
            let Ok(mut signed) = mock.sign(control.version, control.items.clone()) else {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            };
            if control.bad_signature {
                signed.signature = URL_SAFE_NO_PAD.encode([0; 64]);
            }
            response.blacklist = Some(signed);
        }
    }
    Json(response).into_response()
}
async fn events(State(mock): State<Mock>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if !authenticated(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(events) = body.get("events") else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(events) = serde_json::from_value::<Vec<ClientEvent>>(events.clone()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(mut control) = mock.control.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    control.event_requests.push(events.clone());
    if let Some(status) = control.event_status {
        return StatusCode::from_u16(status)
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
            .into_response();
    }
    if let Some(ended) = control.connection_ended_at {
        let errors: Vec<Value> = events
            .iter()
            .enumerate()
            .filter(|(_, event)| event.fields.occurred_at.is_some_and(|at| at > ended))
            .map(|(index, _)| {
                json!({"field": format!("events[{index}].occurred_at"),
                       "message": "ocorreu fora do período da sessão"})
            })
            .collect();
        if !errors.is_empty() {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"status": 422, "errors": errors})),
            )
                .into_response();
        }
    }
    match control.mode {
        Mode::RateLimit => (
            StatusCode::TOO_MANY_REQUESTS,
            [("Retry-After", "1")],
            Json(json!({})),
        )
            .into_response(),
        Mode::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            [("Retry-After", "1")],
            Json(json!({})),
        )
            .into_response(),
        Mode::Accept | Mode::MalformedConfirmation => {
            let count = events.len();
            for event in events {
                if !control
                    .accepted
                    .iter()
                    .any(|old| old.fields.id == event.fields.id)
                {
                    control.accepted.push(event);
                }
            }
            if control.mode == Mode::MalformedConfirmation {
                return (StatusCode::ACCEPTED, Json(json!({}))).into_response();
            }
            (StatusCode::ACCEPTED,Json(json!({"accepted":count,"received_at":chrono::DateTime::<chrono::Utc>::from(SystemTime::now())}))).into_response()
        }
    }
}
/// Saída voluntária (`PT-PD-05`), como na API: `200` com a participação encerrada,
/// `409` se ela não está aprovada ou já terminou. A conexão termina agora, e eventos
/// ocorridos depois passam a ser recusados.
async fn leave(State(mock): State<Mock>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if !authenticated(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(mut control) = mock.control.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if let Some(status) = control.leave_status {
        return StatusCode::from_u16(status)
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
            .into_response();
    }
    if Uuid::parse_str(&id).ok() != Some(Uuid::from_u128(100)) {
        return StatusCode::NOT_FOUND.into_response();
    }
    if control.participation_status != ParticipationStatus::Approved {
        return StatusCode::CONFLICT.into_response();
    }
    control.participation_status = ParticipationStatus::Ended;
    control.connection_ended_at = Some(SystemTime::now().into());
    let accepted = control.accepted.len();
    control.leaves.push(accepted);
    Json(json!({"id": id, "status": "ended"})).into_response()
}
/// Mesmo contrato do Serviço de Evidências (argos-evidence, README): token da prova,
/// `image/jpeg`, `X-Argos-Sha256`, até 2.000.000 bytes, idempotente pelo id.
async fn evidence(
    State(mock): State<Mock>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Ok(mut control) = mock.control.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    control.print_requests += 1;
    let expected = format!("Bearer {}", control.proof_token);
    if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some(expected.as_str()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if let Some(status) = control.print_status {
        let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        return (status, [("Retry-After", "1")]).into_response();
    }
    let declared = headers
        .get("x-argos-sha256")
        .and_then(|v| v.to_str().ok())
        .filter(|v| {
            v.len() == 64
                && v.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .map(str::to_owned);
    let (Ok(id), Some(declared)) = (Uuid::parse_str(&id), declared) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if headers.get("content-type").and_then(|v| v.to_str().ok()) != Some("image/jpeg") {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    if body.len() > PRINT_LIMIT {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    if !body.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    if hex::encode(Sha256::digest(&body)) != declared {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    if let Some(old) = control.prints.iter().find(|print| print.id == id) {
        return if old.sha256 == declared {
            StatusCode::OK.into_response()
        } else {
            StatusCode::CONFLICT.into_response()
        };
    }
    control.prints.push(ReceivedPrint {
        id,
        sha256: declared,
        size: body.len(),
    });
    if control.print_lost_response {
        return (StatusCode::SERVICE_UNAVAILABLE, [("Retry-After", "1")]).into_response();
    }
    StatusCode::CREATED.into_response()
}
