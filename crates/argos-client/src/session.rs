//! Em que etapa o aluno está: login, aviso, código, aguardando aprovação ou em prova.
//!
//! Só regras, sem Windows e sem rede, para serem testadas no `cargo test`. As páginas
//! locais e a bandeja leem e mudam este estado; o token em si fica no módulo do login.

mod code;

use std::time::SystemTime;

use code::{CodeError, SessionCode};

/// Etapa atual do cliente, na ordem do fluxo das telas (1 · Login › 2 · Aviso › 3 · Código › 4 · Aprovação).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Ainda não entrou pelo SUAP.
    SignedOut,
    /// Entrou e precisa ler e aceitar o aviso de monitoramento.
    Notice,
    /// Recusou o aviso: não segue para o código (CT-022, TRN-21).
    NoticeRefused,
    /// Aceitou o aviso e precisa digitar o código da sessão.
    Code,
    /// Pediu para entrar e aguarda o professor (o envio do pedido é da T24).
    Waiting,
    /// Aprovado: prova em andamento. Ícone colorido e "Sair" indisponível.
    InExam,
}

/// Ação pedida numa etapa em que ela não cabe (por exemplo, código antes do aviso).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("ação indisponível na etapa {0:?}")]
pub struct WrongPhase(pub Phase);

/// Erro ao enviar o código: etapa errada ou código fora do formato.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SubmitCodeError {
    #[error(transparent)]
    WrongPhase(#[from] WrongPhase),
    #[error(transparent)]
    InvalidCode(#[from] CodeError),
}

/// Estado do cliente na conta do aluno.
#[derive(Debug, Clone)]
pub struct ClientState {
    phase: Phase,
    /// Quando o aviso foi aceito; vai no pedido de ingresso (T24).
    accepted_at: Option<SystemTime>,
    session_code: Option<SessionCode>,
    /// O token venceu e não renovou (PT-PD-14): a bandeja pede novo login,
    /// mas a etapa não volta atrás e o monitoramento continua.
    login_expired: bool,
}

impl Default for ClientState {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientState {
    pub fn new() -> Self {
        Self {
            phase: Phase::SignedOut,
            accepted_at: None,
            session_code: None,
            login_expired: false,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "vai no pedido de ingresso (T24)")
    )]
    pub fn accepted_at(&self) -> Option<SystemTime> {
        self.accepted_at
    }

    pub fn session_code(&self) -> Option<&SessionCode> {
        self.session_code.as_ref()
    }

    pub fn login_expired(&self) -> bool {
        self.login_expired
    }

    /// Login concluído. O primeiro login leva ao aviso; um novo login depois do
    /// token vencido só limpa o aviso de login vencido e mantém a etapa.
    pub fn signed_in(&mut self) {
        self.login_expired = false;
        if self.phase == Phase::SignedOut {
            self.phase = Phase::Notice;
        }
    }

    /// O token venceu e não renovou. Antes de entrar na sessão, volta ao início;
    /// depois do pedido de ingresso, mantém a etapa e só marca para pedir novo login.
    pub fn token_expired(&mut self) {
        match self.phase {
            Phase::Waiting | Phase::InExam => self.login_expired = true,
            _ => *self = Self::new(),
        }
    }

    /// "Li e aceito o monitoramento": guarda a data e hora e segue para o código.
    pub fn accept_notice(&mut self, now: SystemTime) -> Result<(), WrongPhase> {
        match self.phase {
            Phase::Notice | Phase::NoticeRefused => {
                self.accepted_at = Some(now);
                self.phase = Phase::Code;
                Ok(())
            }
            other => Err(WrongPhase(other)),
        }
    }

    /// "Não aceito": não segue para o código. O aluno pode reler e aceitar depois.
    pub fn refuse_notice(&mut self) -> Result<(), WrongPhase> {
        match self.phase {
            Phase::Notice | Phase::NoticeRefused => {
                self.accepted_at = None;
                self.phase = Phase::NoticeRefused;
                Ok(())
            }
            other => Err(WrongPhase(other)),
        }
    }

    /// "Pedir para entrar": valida o formato do código e passa a aguardar o professor.
    pub fn submit_code(&mut self, input: &str) -> Result<(), SubmitCodeError> {
        if self.phase != Phase::Code || self.accepted_at.is_none() {
            return Err(WrongPhase(self.phase).into());
        }
        self.session_code = Some(SessionCode::parse(input)?);
        self.phase = Phase::Waiting;
        Ok(())
    }

    /// O professor aprovou o ingresso (chega pela API na T24).
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "chamado quando a API aprovar o ingresso (T24)")
    )]
    pub fn approved(&mut self) -> Result<(), WrongPhase> {
        match self.phase {
            Phase::Waiting => {
                self.phase = Phase::InExam;
                Ok(())
            }
            other => Err(WrongPhase(other)),
        }
    }

    /// O ícone fica colorido só durante a prova; fora dela, cinza.
    pub fn in_session(&self) -> bool {
        self.phase == Phase::InExam
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn after_login() -> ClientState {
        let mut state = ClientState::new();
        state.signed_in();
        state
    }

    #[test]
    fn starts_signed_out_and_login_leads_to_notice() {
        let mut state = ClientState::new();
        assert_eq!(state.phase(), Phase::SignedOut);

        state.signed_in();

        assert_eq!(state.phase(), Phase::Notice);
    }

    #[test]
    fn accepting_the_notice_records_the_time_and_goes_to_code() {
        let mut state = after_login();

        assert_eq!(state.accept_notice(at(1_000)), Ok(()));

        assert_eq!(state.phase(), Phase::Code);
        assert_eq!(state.accepted_at(), Some(at(1_000)));
    }

    #[test]
    fn refusing_the_notice_blocks_the_code() {
        let mut state = after_login();

        assert_eq!(state.refuse_notice(), Ok(()));

        assert_eq!(state.phase(), Phase::NoticeRefused);
        assert_eq!(state.accepted_at(), None);
        assert_eq!(
            state.submit_code("K7M2QX"),
            Err(WrongPhase(Phase::NoticeRefused).into())
        );
    }

    #[test]
    fn after_refusing_the_student_can_still_accept() {
        let mut state = after_login();
        state.refuse_notice().ok();

        assert_eq!(state.accept_notice(at(2_000)), Ok(()));

        assert_eq!(state.phase(), Phase::Code);
    }

    #[test]
    fn notice_cannot_be_answered_before_login() {
        let mut state = ClientState::new();

        assert_eq!(
            state.accept_notice(at(1)),
            Err(WrongPhase(Phase::SignedOut))
        );
        assert_eq!(state.refuse_notice(), Err(WrongPhase(Phase::SignedOut)));
    }

    #[test]
    fn valid_code_goes_to_waiting_with_the_normalized_code() {
        let mut state = after_login();
        state.accept_notice(at(1)).ok();

        assert_eq!(state.submit_code(" k7m2qx "), Ok(()));

        assert_eq!(state.phase(), Phase::Waiting);
        assert_eq!(
            state.session_code().map(SessionCode::as_str),
            Some("K7M2QX")
        );
    }

    #[test]
    fn invalid_code_stays_on_the_code_page() {
        let mut state = after_login();
        state.accept_notice(at(1)).ok();

        assert_eq!(state.submit_code("K7"), Err(CodeError::WrongLength.into()));

        assert_eq!(state.phase(), Phase::Code);
        assert_eq!(state.session_code(), None);
    }

    #[test]
    fn icon_is_colored_only_during_the_exam() {
        let mut state = after_login();
        state.accept_notice(at(1)).ok();
        state.submit_code("K7M2QX").ok();
        assert!(!state.in_session());

        assert_eq!(state.approved(), Ok(()));

        assert!(state.in_session());
    }

    #[test]
    fn expired_token_before_the_request_restarts_the_flow() {
        let mut state = after_login();
        state.accept_notice(at(1)).ok();

        state.token_expired();

        assert_eq!(state.phase(), Phase::SignedOut);
        assert_eq!(state.accepted_at(), None);
    }

    #[test]
    fn expired_token_during_the_exam_keeps_the_exam_and_asks_for_login() {
        let mut state = after_login();
        state.accept_notice(at(1)).ok();
        state.submit_code("K7M2QX").ok();
        state.approved().ok();

        state.token_expired();

        assert_eq!(state.phase(), Phase::InExam);
        assert!(state.login_expired());

        state.signed_in();

        assert_eq!(state.phase(), Phase::InExam);
        assert!(!state.login_expired());
    }
}
