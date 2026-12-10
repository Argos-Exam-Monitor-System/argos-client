//! Ícone na área de notificação (T10): o que mostrar em cada estado.
//!
//! O menu não tem "Sair": o aluno não fecha o ARGOS (PT-PD-06). O "Sair da
//! sessão" da PT-PD-05 encerra a participação, não o programa, e só fica ativo com a
//! prova em andamento (SPEC-015, 7.1).
//!
//! Organização: este módulo decide a dica e se o ícone é colorido; `icon` desenha
//! o olho em pixels; `win` (só no Windows) cria o ícone, o menu e o laço de
//! mensagens. As duas primeiras partes não usam o Windows e são testadas no `cargo test`.

mod icon;
#[cfg(windows)]
mod win;

#[cfg(windows)]
pub use win::run;

use crate::session::{ClientState, Phase};

/// Tudo o que a bandeja precisa refletir do estado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrayView {
    pub colored: bool,
    /// "Sair da sessão" ativo no menu.
    pub can_leave: bool,
    phase: Phase,
    login_expired: bool,
}

impl TrayView {
    pub fn of(state: &ClientState) -> Self {
        Self {
            colored: state.in_session(),
            can_leave: state.can_leave(),
            phase: state.phase(),
            login_expired: state.login_expired(),
        }
    }

    /// Dica do ícone (o texto que aparece ao passar o mouse).
    pub fn tooltip(&self) -> &'static str {
        if self.login_expired {
            return "ARGOS · login vencido: clique para entrar de novo";
        }
        match self.phase {
            Phase::SignedOut => "ARGOS · fora da sessão: clique para entrar",
            Phase::Notice | Phase::NoticeRefused => "ARGOS · falta aceitar o aviso",
            Phase::Code => "ARGOS · falta o código da sessão",
            Phase::Waiting => "ARGOS · aguardando o professor",
            Phase::InExam => "ARGOS · prova em andamento",
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    fn in_exam() -> ClientState {
        let mut state = ClientState::new();
        state.signed_in();
        state.accept_notice(SystemTime::UNIX_EPOCH).unwrap();
        state.submit_code("K7M2QX").unwrap();
        state.approved().unwrap();
        state
    }

    #[test]
    fn gray_outside_the_exam() {
        let view = TrayView::of(&ClientState::new());

        assert!(!view.colored);
        assert!(!view.can_leave);
        assert_eq!(view.tooltip(), "ARGOS · fora da sessão: clique para entrar");
    }

    #[test]
    fn colored_during_the_exam() {
        let view = TrayView::of(&in_exam());

        assert!(view.colored);
        assert!(view.can_leave);
        assert_eq!(view.tooltip(), "ARGOS · prova em andamento");
    }

    #[test]
    fn expired_login_asks_for_a_new_login_but_keeps_the_exam_look() {
        let mut state = in_exam();
        state.token_expired();

        let view = TrayView::of(&state);

        assert!(view.colored);
        assert!(view.tooltip().contains("entrar de novo"));
    }

    #[test]
    fn view_changes_when_the_phase_changes() {
        let mut state = ClientState::new();
        let before = TrayView::of(&state);
        state.signed_in();

        assert_ne!(before, TrayView::of(&state));
    }
}
