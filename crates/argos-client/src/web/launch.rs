//! Link de abertura e cookie de sessão das páginas locais.
//!
//! A cada clique, a bandeja pede um link `/abrir/{token}` de uso único, que vale
//! [`LAUNCH_TTL`]. O navegador troca o link pelo cookie [`SESSION_COOKIE`] e, a
//! partir daí, só ele abre as páginas. Cada abertura troca o cookie.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Redirect, Response};
use oauth2::CsrfToken;

use super::App;

/// Link de abertura criado pela bandeja: `/abrir/{token}`.
pub(super) const LAUNCH_PREFIX: &str = "/abrir/";
/// Quanto tempo o link de abertura vale depois do clique na bandeja.
const LAUNCH_TTL: Duration = Duration::from_secs(2 * 60);
/// Links de abertura ainda não usados guardados ao mesmo tempo; o mais velho sai.
const MAX_LAUNCHES: usize = 8;
/// Nome do cookie de sessão das páginas.
pub(super) const SESSION_COOKIE: &str = "argos_sessao";

/// Página que o link de abertura mostra depois de dar o cookie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A etapa atual (login, aviso, código ou status).
    Entry,
    /// O status, para o "Ver status" da bandeja.
    Status,
    /// A confirmação do "Sair da sessão" (`PT-PD-05`).
    Leave,
}

impl Target {
    fn path(self) -> &'static str {
        match self {
            Self::Entry => "/",
            Self::Status => "/status",
            Self::Leave => "/sair",
        }
    }
}
/// Link de abertura ainda não usado.
pub(super) struct Launch {
    token: String,
    pub(super) expires: Instant,
    target: Target,
}

/// Comparação em tempo constante, para o tempo de resposta não entregar o segredo.
pub(super) fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

impl App {
    /// Cria um link de abertura de uso único para a bandeja passar ao navegador.
    pub fn launch_url(&self, target: Target) -> String {
        let token = CsrfToken::new_random().secret().clone();
        let now = Instant::now();
        let mut inner = self.lock();
        inner.launches.retain(|launch| launch.expires > now);
        if inner.launches.len() >= MAX_LAUNCHES {
            inner.launches.remove(0);
        }
        inner.launches.push(Launch {
            token: token.clone(),
            expires: now + LAUNCH_TTL,
            target,
        });
        format!("{}{LAUNCH_PREFIX}{token}", self.origin)
    }

    /// O pedido traz o cookie de sessão que vale agora?
    pub(super) fn has_session(&self, headers: &HeaderMap) -> bool {
        let inner = self.lock();
        let Some(expected) = inner.session.as_deref() else {
            return false;
        };
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .any(|(name, value)| name == SESSION_COOKIE && same_secret(value, expected))
    }
}

/// Troca o link de abertura (uso único) pelo cookie de sessão e segue para a página.
pub(super) async fn open_launch(
    State(app): State<Arc<App>>,
    Path(token): Path<String>,
) -> Response {
    let now = Instant::now();
    let mut inner = app.lock();
    inner.launches.retain(|launch| launch.expires > now);
    let found = inner
        .launches
        .iter()
        .position(|launch| same_secret(&launch.token, &token));
    let Some(index) = found else {
        drop(inner);
        return app.refused();
    };
    let launch = inner.launches.swap_remove(index);
    let session = CsrfToken::new_random().secret().clone();
    inner.session = Some(session.clone());
    drop(inner);
    // `Lax` e não `Strict`: a volta do Keycloak (outro site) para `/callback` e daí para
    // as páginas precisa levar o cookie. Sem `Max-Age`: some quando o navegador fecha.
    let cookie = format!("{SESSION_COOKIE}={session}; Path=/; HttpOnly; SameSite=Lax");
    (
        [(header::SET_COOKIE, cookie)],
        Redirect::to(launch.target.path()),
    )
        .into_response()
}
