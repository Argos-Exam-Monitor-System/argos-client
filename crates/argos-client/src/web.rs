//! Servidor local em `127.0.0.1` (CLI-C1): recebe o retorno do login e serve as
//! páginas de aviso, código e status no navegador do sistema.
//!
//! Proteções:
//! - escuta só em `127.0.0.1`, numa porta livre escolhida pelo sistema;
//! - as páginas só abrem com o cookie de sessão `argos_sessao` (`HttpOnly`,
//!   `SameSite=Lax`). Quem dá o cookie é o link de abertura `/abrir/{token}`, que
//!   a bandeja cria a cada clique: token aleatório de 128 bits, vale uma vez e por
//!   2 minutos. Assim nenhuma URL guardada no histórico abre as páginas, e cada
//!   abertura troca o cookie (o anterior deixa de valer);
//! - o `Host` tem de ser `127.0.0.1:{porta}` (contra DNS rebinding) e um POST com
//!   `Origin` de outro site é recusado;
//! - `/callback` não pede o cookie, mas só termina um login iniciado aqui (`state` + PKCE);
//! - respostas sem cache, sem `Referer` para fora e sem poder abrir dentro de outro site.
//!
//! Organização: `launch` (link de abertura e cookie), `handlers` (as rotas das
//! páginas), `pages` (os templates Askama) e `tests` (testes HTTP do servidor).

mod handlers;
mod launch;
mod pages;
#[cfg(test)]
mod tests;

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use tokio::net::TcpListener;

use crate::login::{CALLBACK_PATH, Http, Identity, LoginConfig, LoginError, PendingLogin, Tokens};
use crate::service_link::ServiceLink;
use crate::session::{ClientState, Phase};
use argos_client::update::UpdateGate;
pub use launch::Target;
use launch::{LAUNCH_PREFIX, Launch, open_launch};
use pages::PageContext;

/// Renova o token quando falta menos que isto para vencer.
const REFRESH_MARGIN: Duration = Duration::from_secs(5 * 60);
/// De quanto em quanto tempo o servidor confere se precisa renovar.
const REFRESH_CHECK: Duration = Duration::from_secs(30);

/// Prefixo de todas as páginas.
const BASE: &str = "/";
/// Favicon, aberto sem cookie (o navegador às vezes pede sem mandar cookies).
const ICON_PATH: &str = "/icon.svg";

const SECURITY_HEADERS: [(header::HeaderName, &str); 5] = [
    (header::CACHE_CONTROL, "no-store"),
    // `same-origin`: nada de Referer (com o link de abertura) para o Keycloak ou outro
    // site, e o navegador continua mandando o `Origin` certo nos formulários desta página.
    (header::REFERRER_POLICY, "same-origin"),
    (header::X_FRAME_OPTIONS, "DENY"),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'",
    ),
];

/// Falha ao montar o servidor local.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error(transparent)]
    Login(#[from] LoginError),
    #[error("não foi possível criar o cliente HTTP: {0}")]
    Http(#[from] crate::login::HttpError),
}

/// Estado da bandeja compartilhado entre as páginas, o login e o ícone.
pub struct App {
    /// `http://127.0.0.1:{porta}`.
    origin: String,
    /// `127.0.0.1:{porta}`, o único `Host` aceito.
    host: String,
    login: LoginConfig,
    http: Http,
    link: Arc<dyn ServiceLink>,
    inner: Mutex<Inner>,
    backend: Mutex<Option<Backend>>,
    /// Procura de atualização do login: com versão nova pendente, o ingresso espera (D-04).
    update: Mutex<Arc<UpdateGate>>,
    /// Serializa a publicação de credenciais com a saída; nunca durante a rede do login.
    auth_change: tokio::sync::Mutex<()>,
}
#[derive(Clone)]
pub(super) struct Backend {
    pub agent: Arc<argos_client::agent::Agent>,
    pub snapshot: Arc<dyn argos_collectors::InitialSnapshotProvider>,
}
#[derive(Default)]
struct Inner {
    state: ClientState,
    tokens: Option<Tokens>,
    identity: Option<Identity>,
    pending: Option<PendingLogin>,
    launches: Vec<Launch>,
    /// Valor do cookie de sessão que vale agora; `None` até a primeira abertura.
    session: Option<String>,
    enrolling: bool,
    /// Um "Sair da sessão" em andamento: o segundo clique não pede outra saída.
    leaving: bool,
    auth_generation: uuid::Uuid,
    signed_out: bool,
    signing_out: bool,
    revoke_failed: bool,
}

/// Abre a porta do servidor local: `127.0.0.1`, porta livre escolhida pelo sistema.
pub async fn bind() -> std::io::Result<TcpListener> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await
}

impl App {
    /// `port` é a porta já aberta por [`bind`]; `issuer` é a URL do realm.
    pub fn new(port: u16, issuer: &str, link: Arc<dyn ServiceLink>) -> Result<Arc<Self>, AppError> {
        let host = format!("127.0.0.1:{port}");
        let origin = format!("http://{host}");
        let login = LoginConfig::new(issuer, &format!("{origin}{CALLBACK_PATH}"))?;
        Ok(Arc::new(Self {
            origin,
            host,
            login,
            http: Http::new()?,
            link,
            inner: Mutex::new(Inner::default()),
            backend: Mutex::new(None),
            update: Mutex::new(Arc::new(UpdateGate::up_to_date())),
            auth_change: tokio::sync::Mutex::new(()),
        }))
    }
    /// Cópia do estado atual, para a bandeja escolher o ícone e o menu.
    pub fn snapshot(&self) -> ClientState {
        self.lock().state.clone()
    }
    pub fn connect_agent(
        &self,
        agent: Arc<argos_client::agent::Agent>,
        snapshot: Arc<dyn argos_collectors::InitialSnapshotProvider>,
    ) {
        *self.backend.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(Backend { agent, snapshot });
    }
    /// Troca a procura de atualização; sem chamar, o ingresso nunca espera atualização.
    pub fn set_update_gate(&self, gate: Arc<UpdateGate>) {
        *self.update.lock().unwrap_or_else(PoisonError::into_inner) = gate;
    }
    pub(super) fn update_gate(&self) -> Arc<UpdateGate> {
        Arc::clone(&self.update.lock().unwrap_or_else(PoisonError::into_inner))
    }
    pub(super) fn backend(&self) -> Option<Backend> {
        self.backend
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
    pub async fn keep_agent_state(self: Arc<Self>) {
        loop {
            let generation = self.lock().auth_generation;
            if let Some(backend) = self.backend()
                && let Ok(view) = backend.agent.view().await
            {
                self.apply_agent_view(generation, &view);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    fn apply_agent_view(&self, generation: uuid::Uuid, view: &argos_client::agent::AgentView) {
        let mut inner = self.lock();
        if inner.auth_generation == generation && !inner.signed_out && !inner.signing_out {
            inner.state.apply_protocol(view);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // Um painel numa thread não deve derrubar a bandeja: segue com o estado como está.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Rotas do servidor local.
    pub fn router(self: &Arc<Self>) -> Router {
        handlers::routes()
            .route(&format!("{LAUNCH_PREFIX}{{token}}"), get(open_launch))
            .layer(middleware::from_fn_with_state(Arc::clone(self), guard))
            .with_state(Arc::clone(self))
    }
    /// Guarda os tokens novos, entrega ao serviço e avança o estado.
    fn store_tokens(&self, tokens: Tokens, generation: uuid::Uuid) -> bool {
        let mut inner = self.lock();
        if inner.auth_generation != generation || inner.signing_out {
            return false;
        }
        if let Some(backend) = self.backend()
            && let Some(owner) = tokens.owner_key()
        {
            let _ = backend.agent.set_token(
                &owner,
                argos_client::agent::Secret::new(tokens.access_token().secret().clone()),
                tokens.expires_at(),
            );
        }
        if let Err(error) = self.link.deliver_token((&tokens).into()) {
            eprintln!("ARGOS: {error}");
        }
        inner.identity = tokens.identity();
        inner.tokens = Some(tokens);
        inner.state.signed_in();
        inner.signed_out = false;
        inner.revoke_failed = false;
        true
    }

    /// Renova o token perto do vencimento. Se venceu e não renovou, marca para novo login (PT-PD-14).
    pub async fn refresh_if_needed(&self, now: SystemTime) {
        let (tokens, generation) = {
            let inner = self.lock();
            match &inner.tokens {
                Some(tokens) if tokens.needs_refresh(now, REFRESH_MARGIN) && !inner.signing_out => {
                    (tokens.clone(), inner.auth_generation)
                }
                _ => return,
            }
        };
        let result = self.login.refresh(&self.http, &tokens).await;
        let _change = self.auth_change.lock().await;
        if self.lock().auth_generation != generation {
            return;
        }
        match result {
            Ok(fresh) => {
                self.store_tokens(fresh, generation);
            }
            Err(_) if tokens.expires_at() <= now => {
                let mut inner = self.lock();
                inner.tokens = None;
                inner.state.token_expired();
                if inner.state.phase() == Phase::SignedOut {
                    inner.identity = None;
                }
            }
            // Ainda não venceu: tenta de novo na próxima conferência.
            Err(_) => {}
        }
    }

    /// Laço que confere a validade do token enquanto o cliente roda.
    pub async fn keep_login_fresh(self: Arc<Self>) {
        let mut tick = tokio::time::interval(REFRESH_CHECK);
        loop {
            tick.tick().await;
            self.refresh_if_needed(SystemTime::now()).await;
        }
    }

    fn page(&self, inner: &Inner, render: impl FnOnce(&PageContext<'_>) -> String) -> Html<String> {
        let ctx = PageContext {
            base: BASE,
            identity: inner.identity.as_ref(),
            login_expired: inner.state.login_expired(),
            can_logout: !inner.enrolling
                && !inner.signing_out
                && matches!(
                    inner.state.phase(),
                    Phase::Notice | Phase::NoticeRefused | Phase::Code
                ),
        };
        Html(render(&ctx))
    }

    fn go(&self, page: &str) -> Response {
        Redirect::to(&format!("{BASE}{page}")).into_response()
    }

    /// Resposta para quem chega sem cookie ou com link de abertura vencido. Não mostra
    /// nome nem etapa: quem pediu pode não ser o aluno.
    fn refused(&self) -> Response {
        let ctx = PageContext {
            base: BASE,
            identity: None,
            login_expired: false,
            can_logout: false,
        };
        let html = pages::message(
            &ctx,
            Phase::SignedOut,
            "Abra pelo ícone do ARGOS",
            "Por segurança, estas páginas só abrem pelo ícone do ARGOS na área de notificação, perto do relógio. Clique nele para continuar.",
            None,
        );
        (StatusCode::FORBIDDEN, Html(html)).into_response()
    }

    #[cfg(test)]
    fn force_signed_in(&self) {
        self.lock().state.signed_in();
    }
}

/// Confere `Host`, `Origin` e o cookie de sessão e põe os cabeçalhos de segurança em
/// toda resposta.
async fn guard(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let host_ok = headers
        .get(header::HOST)
        .is_some_and(|host| host.as_bytes() == app.host.as_bytes());
    let origin_ok = request.method() != Method::POST
        || headers
            .get(header::ORIGIN)
            .is_none_or(|origin| origin.as_bytes() == app.origin.as_bytes());
    let path = request.uri().path();
    let without_cookie =
        path == CALLBACK_PATH || path == ICON_PATH || path.starts_with(LAUNCH_PREFIX);
    let session_ok = without_cookie || app.has_session(headers);

    let mut response = if !(host_ok && origin_ok) {
        StatusCode::FORBIDDEN.into_response()
    } else if !session_ok {
        app.refused()
    } else {
        next.run(request).await
    };
    let headers = response.headers_mut();
    for (name, value) in SECURITY_HEADERS {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}
