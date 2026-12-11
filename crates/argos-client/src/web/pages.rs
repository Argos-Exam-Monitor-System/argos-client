//! Páginas locais: aviso, código e status (CLI-C1).
//!
//! O HTML fica nos templates Askama em `templates/` (layout comum em `base.html`,
//! CSS em `style.css`), compilados para dentro do executável. O Askama escapa
//! todo valor por padrão, então texto vindo de fora (nome, matrícula, código
//! digitado, dados da API na T24) não vira HTML.
//!
//! Páginas sem JavaScript e sem nada carregado de fora (nem fontes): o servidor
//! local manda uma Content-Security-Policy que só aceita o CSS da própria página.

use askama::Template;

use crate::login::Identity;
use crate::session::Phase;

/// Segundos entre as atualizações automáticas da página de status.
pub const STATUS_REFRESH_SECS: u32 = 5;

const STEPS: [&str; 4] = ["1 · Login", "2 · Aviso", "3 · Código", "4 · Aprovação"];

/// O que toda página precisa saber: base das rotas, quem entrou e se o login venceu.
pub struct PageContext<'a> {
    /// Prefixo das rotas, por exemplo `/`.
    pub base: &'a str,
    pub identity: Option<&'a Identity>,
    pub login_expired: bool,
    pub can_logout: bool,
}

/// Dados do layout comum (`base.html`).
struct Frame<'a> {
    title: &'a str,
    base: &'a str,
    name: Option<&'a str>,
    matricula: Option<&'a str>,
    login_expired: bool,
    can_logout: bool,
    /// Etapa destacada no topo, de 1 a 4.
    step: usize,
    refresh_secs: Option<u32>,
}

impl<'a> Frame<'a> {
    fn new(title: &'a str, ctx: &PageContext<'a>, phase: Phase) -> Self {
        Self {
            title,
            base: ctx.base,
            name: ctx.identity.map(Identity::display_name),
            matricula: ctx.identity.and_then(|id| id.matricula.as_deref()),
            login_expired: ctx.login_expired,
            can_logout: ctx.can_logout,
            step: step_of(phase),
            refresh_secs: None,
        }
    }

    /// As quatro etapas, cada uma com a classe do CSS: `done`, `now` ou `next`.
    fn steps(&self) -> [(&'static str, &'static str); 4] {
        let mut number = 0;
        STEPS.map(|label| {
            number += 1;
            let state = match number.cmp(&self.step) {
                std::cmp::Ordering::Less => "done",
                std::cmp::Ordering::Equal => "now",
                std::cmp::Ordering::Greater => "next",
            };
            (label, state)
        })
    }
}

fn step_of(phase: Phase) -> usize {
    match phase {
        Phase::SignedOut => 1,
        Phase::Notice | Phase::NoticeRefused => 2,
        Phase::Code => 3,
        Phase::Waiting | Phase::InExam => 4,
    }
}

#[derive(Template)]
#[template(path = "notice.html")]
struct NoticePage<'a> {
    f: Frame<'a>,
    refused: bool,
}

#[derive(Template)]
#[template(path = "code.html")]
struct CodePage<'a> {
    f: Frame<'a>,
    typed: &'a str,
    error: Option<&'a str>,
}

#[derive(Template)]
#[template(path = "status.html")]
struct StatusPage<'a> {
    f: Frame<'a>,
    in_exam: bool,
    session_code: Option<&'a str>,
    message: Option<&'a str>,
    terminal: bool,
    reenter: bool,
}

#[derive(Template)]
#[template(path = "leave.html")]
struct LeavePage<'a> {
    f: Frame<'a>,
}

#[derive(Template)]
#[template(path = "message.html")]
struct MessagePage<'a> {
    f: Frame<'a>,
    text: &'a str,
    link_href: Option<&'a str>,
    link_label: &'a str,
}

/// Renderiza sem derrubar o servidor: se um template falhar, mostra uma página mínima.
fn render(template: &impl Template) -> String {
    template.render().unwrap_or_else(|error| {
        eprintln!("ARGOS: falha ao montar a página: {error}");
        "<!doctype html><meta charset=\"utf-8\"><title>ARGOS</title><p>Erro ao montar a página. Feche e abra de novo pelo ícone do ARGOS.</p>".to_string()
    })
}

/// Aviso de monitoramento (RF-17). Texto definitivo e base legal continuam pendentes
/// (T43); o selo visual foi removido a pedido do Murilo em 10/12/2026.
pub fn notice(ctx: &PageContext<'_>, refused: bool) -> String {
    let phase = if refused {
        Phase::NoticeRefused
    } else {
        Phase::Notice
    };
    render(&NoticePage {
        f: Frame::new("Aviso de monitoramento", ctx, phase),
        refused,
    })
}

/// Página do código, com o erro de formato quando houver.
pub fn code(ctx: &PageContext<'_>, typed: &str, error: Option<&str>) -> String {
    render(&CodePage {
        f: Frame::new("Código da sessão", ctx, Phase::Code),
        typed,
        error,
    })
}

/// Página de status (aguardando ou em prova), que se atualiza sozinha.
#[cfg(test)]
pub fn status(ctx: &PageContext<'_>, phase: Phase, session_code: Option<&str>) -> String {
    status_runtime(ctx, phase, session_code, None, false, false)
}
pub fn status_runtime(
    ctx: &PageContext<'_>,
    phase: Phase,
    session_code: Option<&str>,
    message: Option<&str>,
    terminal: bool,
    reenter: bool,
) -> String {
    let mut f = Frame::new("Status", ctx, phase);
    f.refresh_secs = Some(STATUS_REFRESH_SECS);
    render(&StatusPage {
        f,
        in_exam: phase == Phase::InExam,
        session_code,
        message,
        terminal,
        reenter,
    })
}

/// Confirmação do "Sair da sessão" (`PT-PD-05`, SPEC-015, P-01).
pub fn leave(ctx: &PageContext<'_>) -> String {
    render(&LeavePage {
        f: Frame::new("Sair da sessão", ctx, Phase::InExam),
    })
}

/// Página de mensagem curta (erro de login, link vencido), com um link para seguir quando houver.
pub fn message(
    ctx: &PageContext<'_>,
    phase: Phase,
    title: &str,
    text: &str,
    link: Option<(&str, &str)>,
) -> String {
    render(&MessagePage {
        f: Frame::new(title, ctx, phase),
        text,
        link_href: link.map(|(href, _)| href),
        link_label: link.map_or("", |(_, label)| label),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx<'a>(identity: Option<&'a Identity>) -> PageContext<'a> {
        PageContext {
            base: "/s/tok/",
            identity,
            login_expired: false,
            can_logout: true,
        }
    }

    #[test]
    fn notice_has_the_required_topics_without_the_removed_copy() {
        let html = notice(&ctx(None), false);

        for topic in [
            "Quando",
            "O que é registrado",
            "título da janela em foco",
            "Captura de tela",
            "Quem vê e por quanto tempo",
            "180 dias",
        ] {
            assert!(html.contains(topic), "falta {topic:?} no aviso");
        }
        assert!(html.contains(r#"action="/s/tok/aviso""#));
        assert!(html.contains(r#"value="aceito""#) && html.contains(r#"value="recuso""#));
        assert!(!html.contains("Texto provisório"));
        assert!(!html.contains("Sem o aceite, o pedido de ingresso não é enviado."));
    }

    #[test]
    fn css_is_embedded_in_the_page() {
        assert!(notice(&ctx(None), false).contains("--papiro: #F2E6C9"));
    }

    #[test]
    fn refused_notice_explains_that_nothing_is_sent() {
        assert!(notice(&ctx(None), true).contains("não será enviado"));
        assert!(!notice(&ctx(None), false).contains("não será enviado"));
    }

    #[test]
    fn identity_is_escaped_in_the_header() {
        let identity = Identity {
            name: Some("<b>Aluno</b>".into()),
            preferred_username: None,
            matricula: Some("2023&1".into()),
        };

        let html = notice(&ctx(Some(&identity)), false);

        assert!(html.contains(r#"<span class="who-name">&#60;b&#62;Aluno&#60;/b&#62;</span>"#));
        assert!(html.contains("matrícula 2023&#38;1"));
        assert!(!html.contains("<b>Aluno</b>"));
    }

    #[test]
    fn code_page_shows_the_error_and_keeps_what_was_typed_escaped() {
        let html = code(&ctx(None), r#""><x"#, Some("O código tem 6 caracteres."));

        assert!(html.contains("O código tem 6 caracteres."));
        assert!(html.contains(r#"aria-invalid="true""#));
        assert!(html.contains("&#34;&#62;&#60;x"));
        assert!(!html.contains(r#""><x"#));
    }

    #[test]
    fn code_page_without_error_is_not_marked_invalid() {
        let html = code(&ctx(None), "", None);

        assert!(!html.contains(r#"aria-invalid="true""#));
        assert!(!html.contains(r#"role="alert""#));
    }

    #[test]
    fn status_page_refreshes_itself() {
        let html = status(&ctx(None), Phase::Waiting, Some("K7M2QX"));

        assert!(html.contains(r#"<meta http-equiv="refresh" content="5">"#));
        assert!(html.contains("K7M2QX"));
        assert!(html.contains("Aguarde o professor"));
        assert!(status(&ctx(None), Phase::InExam, None).contains("prova em andamento"));
        assert!(!notice(&ctx(None), false).contains("http-equiv"));
    }

    #[test]
    fn steps_before_the_current_one_are_done() {
        let html = code(&ctx(None), "", None);

        assert!(html.contains(
            r#"<li class="done"><span class="dot" aria-hidden="true"></span>1 · Login</li>"#
        ));
        assert!(html.contains(
            r#"<li class="done"><span class="dot" aria-hidden="true"></span>2 · Aviso</li>"#
        ));
        assert!(html.contains(
            r#"<li class="next"><span class="dot" aria-hidden="true"></span>4 · Aprovação</li>"#
        ));
    }

    #[test]
    fn pages_use_the_logo_kit() {
        let html = notice(&ctx(None), false);

        assert!(
            html.contains(r#"viewBox="0 150 4109 770""#),
            "falta o logo do kit"
        );
        assert!(html.contains("Monitoramento de provas"));
        assert!(html.contains(r#"href="/s/tok/icon.svg""#));
        assert!(
            status(&ctx(None), Phase::Waiting, None).contains(r#"viewBox="-467 -467 933 933""#)
        );
    }

    #[test]
    fn current_step_is_marked() {
        assert!(
            notice(&ctx(None), false)
                .contains(r#"<li class="now" aria-current="step"><span class="dot" aria-hidden="true"></span>2 · Aviso</li>"#)
        );
        assert!(
            code(&ctx(None), "", None)
                .contains(r#"<li class="now" aria-current="step"><span class="dot" aria-hidden="true"></span>3 · Código</li>"#)
        );
    }

    #[test]
    fn expired_login_shows_a_banner_with_a_login_link() {
        let mut context = ctx(None);
        context.login_expired = true;

        let html = status(&context, Phase::InExam, None);

        assert!(html.contains("Seu login venceu"));
        assert!(html.contains(r#"href="/s/tok/login""#));
    }

    #[test]
    fn message_page_escapes_its_texts() {
        let html = message(
            &ctx(None),
            Phase::SignedOut,
            "Falhou <x>",
            "Texto <y>",
            Some(("/s/tok/login", "Tentar <z>")),
        );

        assert!(html.contains("Falhou &#60;x&#62;"));
        assert!(html.contains("Texto &#60;y&#62;"));
        assert!(html.contains("Tentar &#60;z&#62;"));
    }

    #[test]
    fn leave_page_explains_the_exit_and_offers_both_choices() {
        let html = leave(&ctx(None));

        assert!(html.contains("Sair da sessão antes do fim?"));
        assert!(html.contains("o professor vê que você saiu"));
        assert!(html.contains("o monitoramento continua"));
        assert!(html.contains(r#"action="/s/tok/sair""#) && html.contains(r#"value="sair""#));
        assert!(html.contains(r#"href="/s/tok/status""#));
    }

    #[test]
    fn message_page_without_a_link_has_no_button() {
        let html = message(&ctx(None), Phase::SignedOut, "Título", "Texto", None);

        assert!(html.contains("Texto"));
        assert!(!html.contains(r#"class="btn primary""#));
    }
}
