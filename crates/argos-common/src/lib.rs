//! Código compartilhado entre o cliente e o Serviço de Evidências:
//! os tipos que viajam na rede (evento, heartbeat, ingresso),
//! o HMAC-SHA256 encadeado dos eventos e o SHA-256 dos prints.

mod blacklist;
mod integrity;
mod protocol;
pub mod update;

pub use blacklist::{BlacklistError, BlacklistItem, Jwk, Jwks, SignedBlacklist, VerifiedBlacklist};
pub use integrity::canonical_json;
pub use protocol::*;

pub use integrity::{EventHmacInput, EventSigner, GENESIS_HMAC, IntegrityError, canonical_message};

use serde::{Deserialize, Serialize};

/// Como um achado é classificado (RN-13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Classification {
    /// Evento comum, sem print.
    Record,
    /// Evento blacklisted, com print.
    Alert,
}

impl Classification {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Record => "record",
            Self::Alert => "alert",
        }
    }
}
