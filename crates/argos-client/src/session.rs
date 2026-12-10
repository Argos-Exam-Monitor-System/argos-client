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
    runtime_message: Option<&'static str>,
    runtime_terminal: bool,
    /// O estado atual permite pedir ingresso em outra sessão.
    runtime_reenter: bool,
    manual_entry: bool,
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
            runtime_message: None,
            runtime_terminal: false,
            runtime_reenter: false,
            manual_entry: false,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn accepted_at(&self) -> Option<SystemTime> {
        self.accepted_at
    }

    pub fn session_code(&self) -> Option<&SessionCode> {
        self.session_code.as_ref()
    }

    pub fn login_expired(&self) -> bool {
        self.login_expired
    }

    pub fn runtime_message(&self) -> Option<&'static str> {
        self.runtime_message
    }
    pub fn runtime_terminal(&self) -> bool {
        self.runtime_terminal
    }
    pub fn runtime_can_reenter(&self) -> bool {
        self.runtime_reenter
    }
    /// "Sair da sessão" vale só com a participação aprovada e a prova em andamento
    /// (`PT-PD-05`, SPEC-015, 7.1).
    pub fn can_leave(&self) -> bool {
        self.phase == Phase::InExam && !self.runtime_terminal
    }
    pub fn request_new_session(&mut self) {
        if self.runtime_reenter {
            self.phase = Phase::Notice;
            self.accepted_at = None;
            self.session_code = None;
            self.runtime_message = None;
            self.runtime_terminal = false;
            self.runtime_reenter = false;
            self.manual_entry = true;
        }
    }
    pub fn validate_enrollment_code(&self, input: &str) -> Result<String, SubmitCodeError> {
        if self.phase != Phase::Code || self.accepted_at.is_none() {
            return Err(WrongPhase(self.phase).into());
        }
        Ok(SessionCode::parse(input)?.as_str().to_owned())
    }
    pub fn apply_protocol(&mut self, view: &argos_client::agent::AgentView) {
        use argos_client::agent::RuntimeStatus;
        // Participação encerrada numa execução anterior não conduz a interface: o aluno
        // segue o fluxo normal (aviso e código); o agente só esvazia as pendências dela.
        if view.connection_id.is_none() || view.stale {
            return;
        }
        if self.manual_entry && view.status != RuntimeStatus::Monitoring {
            return;
        }
        self.runtime_terminal = view.status.is_terminal();
        // Sem autorização confirmada também há saída: pedir ingresso de novo.
        self.runtime_reenter = self.runtime_terminal || view.status == RuntimeStatus::Unavailable;
        self.phase = if view.status == RuntimeStatus::Monitoring {
            Phase::InExam
        } else {
            Phase::Waiting
        };
        self.runtime_message = view.issue.or(Some(match view.status {
            RuntimeStatus::Waiting => "Aguarde a aprovação e o início da prova.",
            RuntimeStatus::Monitoring => "A prova está em andamento.",
            RuntimeStatus::Finished => {
                "A sessão foi encerrada. As pendências serão sincronizadas quando houver conexão."
            }
            RuntimeStatus::Rejected => "O pedido de ingresso foi recusado.",
            RuntimeStatus::Replaced => {
                "Este computador foi substituído por outro autorizado pelo professor."
            }
            RuntimeStatus::Unavailable => {
                "Não foi possível confirmar a autorização deste computador."
            }
        }));
        self.login_expired = view.login_required;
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
        self.manual_entry = false;
        Ok(())
    }

    /// O professor aprovou o ingresso (chega pela API na T24).
    #[cfg(test)]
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

    fn view(
        status: argos_client::agent::RuntimeStatus,
        stale: bool,
    ) -> argos_client::agent::AgentView {
        argos_client::agent::AgentView {
            status,
            connection_id: Some(uuid::Uuid::from_u128(1)),
            participation_id: Some(uuid::Uuid::from_u128(2)),
            deadline: None,
            pending: 0,
            blacklist_version: 0,
            login_required: false,
            issue: None,
            stale,
            pending_prints: 0,
        }
    }

    #[test]
    fn finished_participation_from_a_previous_run_does_not_take_over_the_flow() {
        use argos_client::agent::RuntimeStatus;
        let mut state = ClientState::new();
        state.signed_in();
        state.apply_protocol(&view(RuntimeStatus::Finished, true));
        assert_eq!(state.phase(), Phase::Notice);
        assert!(!state.runtime_terminal());
        // A mesma situação nesta execução (não restaurada) é mostrada ao aluno.
        state.apply_protocol(&view(RuntimeStatus::Finished, false));
        assert_eq!(state.phase(), Phase::Waiting);
        assert!(state.runtime_terminal());
    }

    #[test]
    fn unconfirmed_authorization_still_lets_the_student_request_another_session() {
        use argos_client::agent::RuntimeStatus;
        let mut state = ClientState::new();
        state.signed_in();
        state.apply_protocol(&view(RuntimeStatus::Unavailable, false));
        assert!(!state.runtime_terminal());
        assert!(state.runtime_can_reenter());
        state.request_new_session();
        assert_eq!(state.phase(), Phase::Notice);
        // Enquanto o aluno refaz o pedido, só o início real da prova retoma a tela.
        state.apply_protocol(&view(RuntimeStatus::Unavailable, false));
        assert_eq!(state.phase(), Phase::Notice);
        state.apply_protocol(&view(RuntimeStatus::Monitoring, false));
        assert_eq!(state.phase(), Phase::InExam);
        assert!(!state.runtime_can_reenter());
    }

    #[test]
    fn a_collection_resumed_without_network_shows_the_exam_and_asks_for_login() {
        use argos_client::agent::RuntimeStatus;
        let mut state = ClientState::new();
        let mut resumed = view(RuntimeStatus::Monitoring, false);
        resumed.login_required = true;
        // Reinício sem rede, antes de qualquer login nesta execução (SPEC-015, P-04).
        state.apply_protocol(&resumed);
        assert_eq!(state.phase(), Phase::InExam);
        assert!(state.login_expired() && state.in_session() && state.can_leave());
        // Na volta da rede, o login só limpa o aviso: a prova continua na tela.
        state.signed_in();
        assert_eq!(state.phase(), Phase::InExam);
        assert!(!state.login_expired());
    }

    #[test]
    fn leaving_is_offered_only_while_the_exam_is_in_progress() {
        use argos_client::agent::RuntimeStatus;
        let mut state = ClientState::new();
        state.signed_in();
        assert!(!state.can_leave());
        state.apply_protocol(&view(RuntimeStatus::Waiting, false));
        assert!(!state.can_leave());
        state.apply_protocol(&view(RuntimeStatus::Monitoring, false));
        assert!(state.can_leave());
        // Depois da saída confirmada, a participação está encerrada.
        state.apply_protocol(&view(RuntimeStatus::Finished, false));
        assert!(!state.can_leave());
    }
}
