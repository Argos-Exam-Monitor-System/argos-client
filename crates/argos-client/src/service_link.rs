//! Fronteira entre a bandeja (conta do aluno) e o serviço ARGOS (PT-PD-06).
//!
//! Pela decisão de arquitetura, a bandeja entrega o token ao serviço, que roda na conta
//! `NT SERVICE\ArgosAgent`, por um named pipe local. O serviço e o pipe nascem na T32;
//! até lá a entrega fica no mesmo processo, em memória ([`InProcessLink`]). A T32 troca
//! a implementação de [`ServiceLink`] sem mexer na bandeja.

use std::sync::Mutex;
use std::time::SystemTime;

use oauth2::AccessToken;

use crate::login::Tokens;

/// O que a bandeja entrega ao serviço depois de cada login ou renovação.
#[derive(Debug, Clone)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "o serviço ARGOS lê o token na T24/T32")
)]
pub struct TokenHandoff {
    /// Access token do aluno, para o serviço chamar a API (T24). O `Debug` não mostra o valor.
    pub access_token: AccessToken,
    /// Quando o token vence; depois disso o serviço segue com a fila local (PT-PD-14).
    pub expires_at: SystemTime,
}

impl From<&Tokens> for TokenHandoff {
    fn from(tokens: &Tokens) -> Self {
        Self {
            access_token: tokens.access_token().clone(),
            expires_at: tokens.expires_at(),
        }
    }
}

/// Falha ao entregar o token ao serviço.
#[derive(Debug, thiserror::Error)]
#[error("não foi possível entregar o token ao serviço ARGOS: {0}")]
pub struct LinkError(pub String);

/// Canal da bandeja para o serviço ARGOS.
pub trait ServiceLink: Send + Sync {
    /// Entrega (ou substitui) o token do aluno. Nunca grava em disco.
    fn deliver_token(&self, handoff: TokenHandoff) -> Result<(), LinkError>;
    fn clear_token(&self);
}

/// Entrega em memória, no mesmo processo, até o serviço existir (T32).
#[derive(Debug, Default)]
pub struct InProcessLink {
    latest: Mutex<Option<TokenHandoff>>,
}

impl InProcessLink {
    /// Último token entregue.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "usado nos testes; o serviço ARGOS assume na T32")
    )]
    pub fn latest(&self) -> Option<TokenHandoff> {
        self.latest.lock().ok().and_then(|guard| guard.clone())
    }
}

impl ServiceLink for InProcessLink {
    fn clear_token(&self) {
        *self
            .latest
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }

    fn deliver_token(&self, handoff: TokenHandoff) -> Result<(), LinkError> {
        let mut latest = self
            .latest
            .lock()
            .map_err(|_| LinkError("estado interno corrompido".to_string()))?;
        *latest = Some(handoff);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn handoff(token: &str, secs: u64) -> TokenHandoff {
        TokenHandoff {
            access_token: AccessToken::new(token.to_string()),
            expires_at: SystemTime::UNIX_EPOCH + Duration::from_secs(secs),
        }
    }

    #[test]
    fn starts_without_a_token() {
        assert!(InProcessLink::default().latest().is_none());
    }

    #[test]
    fn a_new_login_replaces_the_previous_token() {
        let link = InProcessLink::default();

        link.deliver_token(handoff("primeiro", 10)).unwrap();
        link.deliver_token(handoff("renovado", 20)).unwrap();

        let latest = link.latest().unwrap();
        assert_eq!(latest.access_token.secret(), "renovado");
        assert_eq!(
            latest.expires_at,
            SystemTime::UNIX_EPOCH + Duration::from_secs(20)
        );
    }

    #[test]
    fn debug_does_not_show_the_token() {
        assert!(!format!("{:?}", handoff("segredo", 1)).contains("segredo"));
    }
}
