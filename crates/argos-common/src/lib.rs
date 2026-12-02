//! Código compartilhado entre o cliente e o Serviço de Evidências:
//! os tipos que viajam na rede (evento, heartbeat, ingresso),
//! o HMAC-SHA256 encadeado dos eventos e o SHA-256 dos prints.

/// Como um achado é classificado (RN-13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Classification {
    /// Evento comum, sem print.
    Record,
    /// Evento blacklisted, com print.
    Alert,
}
