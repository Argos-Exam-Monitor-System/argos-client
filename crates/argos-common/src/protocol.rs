//! Contratos HTTP T24. Não contém rede, relógio do sistema ou persistência.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{EventHmacInput, SignedBlacklist};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Created,
    InProgress,
    Finished,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipationStatus {
    Pending,
    Approved,
    Rejected,
    Ended,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct EnrollmentRequest {
    pub code: String,
    pub notice_accepted_at: DateTime<Utc>,
    pub computer_id_hash: String,
    pub hostname: String,
    pub windows_user: String,
    pub os: String,
    pub initial_state: InitialState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrollmentResponse {
    pub participation_id: Uuid,
    pub connection_id: Uuid,
    pub status: ParticipationStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitialState {
    pub programs: Vec<ProgramInfo>,
    pub browser_extensions: Vec<BrowserExtension>,
    pub vscode_extensions: Vec<EditorExtension>,
    pub monitors: Vec<MonitorInfo>,
    pub network: NetworkInfo,
    pub proxy: ProxyInfo,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgramInfo {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signer: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserExtension {
    pub browser: String,
    pub id: String,
    pub name: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditorExtension {
    pub id: String,
    pub name: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub id: String,
    pub primary: bool,
    pub width: u32,
    pub height: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkInfo {
    pub interfaces: Vec<NetworkInterface>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkInterface {
    pub name: String,
    pub r#type: String,
    pub connected: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyInfo {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_config_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeartbeatRequest {
    pub last_sequence: i64,
    pub blacklist_version: i32,
    pub has_credentials: bool,
}

// Sem Debug: a resposta traz segredos. Não imprimir corpos HTTP em erros.
#[derive(Clone, Serialize, Deserialize)]
pub struct HeartbeatResponse {
    pub session_status: SessionStatus,
    pub participation_status: ParticipationStatus,
    pub deadline: DateTime<Utc>,
    pub server_time: DateTime<Utc>,
    pub blacklist_version: i32,
    pub blacklist: Option<SignedBlacklist>,
    pub proof_token: Option<String>,
    pub hmac_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientEvent {
    #[serde(flatten)]
    pub fields: EventHmacInput,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hmac: Option<String>,
}

/// Observação ainda sem identidade/sequência; só a fila autorizada pode atribuí-las.
#[derive(Debug, Clone)]
pub struct Observation {
    pub event_type: String,
    pub data: Map<String, Value>,
    pub evidence_id: Option<Uuid>,
    pub evidence_sha256: Option<String>,
}

impl Observation {
    pub fn new(event_type: &str, data: Map<String, Value>) -> Self {
        Self {
            event_type: event_type.into(),
            data,
            evidence_id: None,
            evidence_sha256: None,
        }
    }
    pub fn is_valid(&self) -> bool {
        CLIENT_EVENT_TYPES.contains(&self.event_type.as_str())
            && match (&self.evidence_id, &self.evidence_sha256) {
                (None, None) => true,
                (Some(_), Some(hash)) => {
                    hash.len() == 64
                        && hash
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                }
                _ => false,
            }
    }
}

pub const CLIENT_EVENT_TYPES: &[&str] = &[
    "monitoring_started",
    "monitoring_stopped",
    "process_started",
    "process_ended",
    "window_focus_changed",
    "window_hidden_from_capture",
    "browser_url_changed",
    "browser_ai_sidebar_opened",
    "browser_extension_detected",
    "vscode_extension_detected",
    "monitor_connected",
    "removable_storage_connected",
    "network_changed",
    "proxy_changed",
    "virtual_machine_detected",
    "debugger_attached",
    "clock_changed",
    "windows_session_locked",
    "windows_session_switched",
    "client_tampering_detected",
];
