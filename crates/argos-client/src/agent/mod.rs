//! Protocolo e fila; tokens/chaves ficam somente nesta execução.
mod api;
mod engine;
mod store;

pub use api::{Api, ApiError};
pub use engine::{Agent, AgentError, AgentView, Monitoring, RuntimeStatus};
pub use store::{Context, Print, PrintCounts, Queue, QueueError};

/// Não serializável e sem Debug do conteúdo.
#[derive(Clone)]
pub struct Secret(String);
impl Secret {
    pub fn new(value: String) -> Self {
        Self(value)
    }
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret([REDACTED])")
    }
}
