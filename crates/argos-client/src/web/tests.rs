//! Testes HTTP do servidor local: um servidor de verdade numa porta livre.

use std::time::Instant;

use reqwest::redirect::Policy;

use super::launch::{SESSION_COOKIE, same_secret};
use super::*;
use crate::service_link::InProcessLink;

#[derive(Default)]
struct LoginMock {
    fail_revoke: std::sync::atomic::AtomicBool,
    hold_refresh: std::sync::atomic::AtomicBool,
    hold_code: std::sync::atomic::AtomicBool,
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
    revoked: Mutex<Vec<std::collections::HashMap<String, String>>>,
}

async fn mock_token(
    State(mock): State<Arc<LoginMock>>,
    axum::extract::Form(form): axum::extract::Form<std::collections::HashMap<String, String>>,
) -> axum::Json<serde_json::Value> {
    use base64::Engine as _;
    use std::sync::atomic::Ordering;
    let refresh = form
        .get("grant_type")
        .is_some_and(|grant| grant == "refresh_token");
    if (refresh && mock.hold_refresh.load(Ordering::SeqCst))
        || (!refresh && mock.hold_code.load(Ordering::SeqCst))
    {
        mock.entered.notify_one();
        mock.release.notified().await;
    }
    let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(
        r#"{"iss":"https://synthetic.invalid","sub":"synthetic-student","name":"Aluno Sintético","matricula":"90000001"}"#);
    axum::Json(serde_json::json!({
        "access_token":format!("e30.{claims}.synthetic"), "token_type":"Bearer",
        "refresh_token":"synthetic-refresh", "expires_in":60
    }))
}

async fn mock_revoke(
    State(mock): State<Arc<LoginMock>>,
    axum::extract::Form(form): axum::extract::Form<std::collections::HashMap<String, String>>,
) -> StatusCode {
    mock.revoked.lock().unwrap().push(form);
    if mock.fail_revoke.load(std::sync::atomic::Ordering::SeqCst) {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::OK
    }
}

async fn signed_in_fixture() -> (Arc<App>, Browser, Arc<LoginMock>, Arc<InProcessLink>) {
    let mock = Arc::new(LoginMock::default());
    let keycloak = bind().await.unwrap();
    let issuer = format!("http://{}/realms/synthetic", keycloak.local_addr().unwrap());
    let routes = Router::new()
        .route(
            "/realms/synthetic/protocol/openid-connect/token",
            axum::routing::post(mock_token),
        )
        .route(
            "/realms/synthetic/protocol/openid-connect/revoke",
            axum::routing::post(mock_revoke),
        )
        .with_state(Arc::clone(&mock));
    tokio::spawn(async move {
        axum::serve(keycloak, routes).await.unwrap();
    });
    let listener = bind().await.unwrap();
    let link = Arc::new(InProcessLink::default());
    let app = App::new(listener.local_addr().unwrap().port(), &issuer, link.clone()).unwrap();
    let router = app.router();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let client = reqwest::Client::builder()
        .redirect(Policy::none())
        .build()
        .unwrap();
    let browser = Browser::open(&app, &client).await;
    let login = browser.get("login").await;
    let target = url::Url::parse(&location(&login)).unwrap();
    let state = target
        .query_pairs()
        .find(|(key, _)| key == "state")
        .unwrap()
        .1
        .into_owned();
    assert_eq!(
        browser
            .get(&format!("callback?code=synthetic&state={state}"))
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    assert!(app.lock().tokens.is_some());
    (app, browser, mock, link)
}

#[tokio::test]
async fn logout_clears_all_local_consumers_and_requires_explicit_new_login() {
    let (app, browser, mock, link) = signed_in_fixture().await;
    let directory = std::env::temp_dir().join(format!("argos-logout-{}", uuid::Uuid::new_v4()));
    let agent = argos_client::agent::Agent::open(
        argos_client::agent::Api::new("http://127.0.0.1:9/api/v1").unwrap(),
        &directory,
    )
    .unwrap();
    {
        let inner = app.lock();
        let tokens = inner.tokens.as_ref().unwrap();
        agent
            .set_token(
                &tokens.owner_key().unwrap(),
                argos_client::agent::Secret::new(tokens.access_token().secret().clone()),
                tokens.expires_at(),
            )
            .unwrap();
    }
    app.connect_agent(Arc::clone(&agent), Arc::new(FailingSnapshot));
    let before = browser.get("aviso").await.text().await.unwrap();
    if let Ok(directory) = std::env::var("ARGOS_LOGOUT_PREVIEW_DIR") {
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            std::path::Path::new(&directory).join("antes-de-deslogar.html"),
            &before,
        )
        .unwrap();
    }
    assert!(before.find("Aluno Sintético").unwrap() < before.find("90000001").unwrap());
    assert!(before.find("90000001").unwrap() < before.find(">Deslogar</button>").unwrap());
    browser.post("aviso", "resposta=aceito").await;
    let logout = browser.post("deslogar", "").await;
    assert_eq!(location(&logout), "/desconectado");
    assert!(agent.owner_key().is_err());
    assert!(link.latest().is_none());
    {
        let inner = app.lock();
        assert!(inner.tokens.is_none() && inner.identity.is_none() && inner.pending.is_none());
        assert_eq!(inner.state.phase(), Phase::SignedOut);
        assert!(inner.state.accepted_at().is_none() && inner.state.session_code().is_none());
    }
    let page = browser.get("desconectado").await.text().await.unwrap();
    if let Ok(directory) = std::env::var("ARGOS_LOGOUT_PREVIEW_DIR") {
        std::fs::write(
            std::path::Path::new(&directory).join("depois-de-deslogar.html"),
            &page,
        )
        .unwrap();
    }
    assert!(page.contains("Entrar com outra conta"));
    assert!(!page.contains("Aluno Sintético") && !page.contains("90000001"));
    assert_eq!(location(&browser.get("").await), "/desconectado");
    let next = location(&browser.get("login").await);
    assert!(next.contains("prompt=login") && next.contains("code_challenge_method=S256"));
    let revoked = mock.revoked.lock().unwrap();
    assert_eq!(revoked.len(), 1);
    assert_eq!(
        revoked[0].get("token").map(String::as_str),
        Some("synthetic-refresh")
    );
    assert_eq!(
        revoked[0].get("client_id").map(String::as_str),
        Some("argos-client")
    );
    assert!(directory.join("events.sqlite3").exists());
}

struct FailingSnapshot;
impl argos_collectors::InitialSnapshotProvider for FailingSnapshot {
    fn capture(
        &self,
    ) -> Result<argos_collectors::ComputerSnapshot, argos_collectors::CollectError> {
        Err(argos_collectors::CollectError("synthetic".into()))
    }
}

#[tokio::test]
async fn logout_remote_failure_keeps_local_credentials_removed() {
    let (app, browser, mock, link) = signed_in_fixture().await;
    mock.fail_revoke
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        location(&browser.post("deslogar", "").await),
        "/desconectado"
    );
    let page = browser.get("desconectado").await.text().await.unwrap();
    assert!(page.contains("Não foi possível confirmar a revogação"));
    assert!(app.lock().tokens.is_none() && link.latest().is_none());
    assert!(location(&browser.get("login").await).contains("prompt=login"));
}

#[tokio::test]
async fn logout_ignores_an_old_agent_view_arriving_after_the_exit() {
    let (app, browser, _, _) = signed_in_fixture().await;
    let generation = app.lock().auth_generation;
    browser.post("deslogar", "").await;
    app.apply_agent_view(
        generation,
        &argos_client::agent::AgentView {
            status: argos_client::agent::RuntimeStatus::Waiting,
            connection_id: Some(uuid::Uuid::new_v4()),
            participation_id: Some(uuid::Uuid::new_v4()),
            deadline: None,
            pending: 0,
            blacklist_version: 0,
            login_required: false,
            issue: None,
            stale: false,
            pending_prints: 0,
        },
    );
    assert_eq!(app.snapshot().phase(), Phase::SignedOut);
    assert_eq!(location(&browser.get("").await), "/desconectado");
}

#[tokio::test]
async fn logout_rejects_get_bad_cookie_and_foreign_origin() {
    let (app, browser, _, _) = signed_in_fixture().await;
    assert_eq!(
        browser.get("deslogar").await.status(),
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(
        browser
            .client
            .post(url(&app, "deslogar"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        browser
            .client
            .post(url(&app, "deslogar"))
            .header(header::COOKIE, &browser.cookie)
            .header(header::ORIGIN, "https://foreign.synthetic.invalid")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert!(app.lock().tokens.is_some());
}

#[tokio::test]
async fn logout_is_blocked_during_enrollment_waiting_and_monitoring() {
    let (app, browser, _, link) = signed_in_fixture().await;
    app.lock().enrolling = true;
    assert_eq!(
        browser.post("deslogar", "").await.status(),
        StatusCode::CONFLICT
    );
    app.lock().enrolling = false;
    browser.post("aviso", "resposta=aceito").await;
    app.lock().state.submit_code("K7M2QX").unwrap();
    assert_eq!(
        browser.post("deslogar", "").await.status(),
        StatusCode::CONFLICT
    );
    let page = browser.get("status").await.text().await.unwrap();
    assert!(page.contains("disabled aria-describedby=\"logout-help\""));
    app.lock().state.approved().unwrap();
    assert_eq!(
        browser.post("deslogar", "").await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(app.snapshot().phase(), Phase::InExam);
    assert!(app.lock().tokens.is_some() && link.latest().is_some());
}

#[tokio::test]
async fn logout_ignores_a_refresh_that_finishes_after_the_exit() {
    let (app, browser, mock, link) = signed_in_fixture().await;
    mock.hold_refresh
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let task = tokio::spawn({
        let app = Arc::clone(&app);
        async move {
            app.refresh_if_needed(SystemTime::now()).await;
        }
    });
    tokio::time::timeout(Duration::from_secs(5), mock.entered.notified())
        .await
        .unwrap();
    browser.post("deslogar", "").await;
    mock.release.notify_one();
    task.await.unwrap();
    assert!(app.lock().tokens.is_none() && link.latest().is_none());
    assert_eq!(app.snapshot().phase(), Phase::SignedOut);
}

#[tokio::test]
async fn logout_ignores_an_old_oidc_callback_finishing_after_the_exit() {
    let (app, browser, mock, link) = signed_in_fixture().await;
    let pending = app.login.start();
    let target = url::Url::parse(pending.url()).unwrap();
    let state = target
        .query_pairs()
        .find(|(key, _)| key == "state")
        .unwrap()
        .1
        .into_owned();
    app.lock().pending = Some(pending);
    mock.hold_code
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let task = tokio::spawn({
        let client = browser.client.clone();
        let target = url(&app, &format!("callback?code=old&state={state}"));
        async move { client.get(target).send().await.unwrap() }
    });
    tokio::time::timeout(Duration::from_secs(5), mock.entered.notified())
        .await
        .unwrap();
    browser.post("deslogar", "").await;
    mock.release.notify_one();
    assert_eq!(location(&task.await.unwrap()), "/desconectado");
    assert!(app.lock().tokens.is_none() && link.latest().is_none());
}

/// Servidor de verdade numa porta livre; o Keycloak aponta para uma porta fechada.
async fn start() -> (Arc<App>, reqwest::Client) {
    let listener = bind().await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = App::new(
        port,
        "http://127.0.0.1:9/realms/argos-test",
        Arc::new(InProcessLink::default()),
    )
    .unwrap();
    let router = app.router();
    tokio::spawn(async move { axum::serve(listener, router).await });
    let client = reqwest::Client::builder()
        .redirect(Policy::none())
        .build()
        .unwrap();
    (app, client)
}

fn location(response: &reqwest::Response) -> String {
    response.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_string()
}

fn url(app: &App, page: &str) -> String {
    format!("{}/{page}", app.origin)
}

/// Navegador que abriu as páginas pelo link da bandeja: guarda o cookie recebido.
struct Browser {
    app: Arc<App>,
    client: reqwest::Client,
    cookie: String,
}

impl Browser {
    async fn open(app: &Arc<App>, client: &reqwest::Client) -> Self {
        let response = client
            .get(app.launch_url(Target::Entry))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        let set_cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
        let cookie = set_cookie.split(';').next().unwrap().to_string();
        Self {
            app: Arc::clone(app),
            client: client.clone(),
            cookie,
        }
    }

    async fn get(&self, page: &str) -> reqwest::Response {
        self.client
            .get(url(&self.app, page))
            .header(header::COOKIE, &self.cookie)
            .send()
            .await
            .unwrap()
    }

    async fn post(&self, page: &str, body: &str) -> reqwest::Response {
        self.client
            .post(url(&self.app, page))
            .header(header::COOKIE, &self.cookie)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::ORIGIN, self.app.origin.as_str())
            .body(body.to_string())
            .send()
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn pages_without_the_cookie_are_refused() {
    let (app, client) = start().await;
    app.force_signed_in();

    let response = client.get(url(&app, "aviso")).send().await.unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let html = response.text().await.unwrap();
    assert!(html.contains("ícone do ARGOS"));
    assert!(!html.contains("Aviso de monitoramento"));
}

#[tokio::test]
async fn a_made_up_cookie_is_refused() {
    let (app, client) = start().await;
    Browser::open(&app, &client).await;

    let response = client
        .get(url(&app, "aviso"))
        .header(header::COOKIE, format!("{SESSION_COOKIE}=inventado"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn launch_link_works_only_once() {
    let (app, client) = start().await;
    let launch = app.launch_url(Target::Entry);

    let first = client.get(&launch).send().await.unwrap();
    let second = client.get(&launch).send().await.unwrap();

    assert_eq!(first.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&first), "/");
    assert_eq!(second.status(), StatusCode::FORBIDDEN);
    assert!(second.headers().get(header::SET_COOKIE).is_none());
}

#[tokio::test]
async fn expired_launch_link_is_refused() {
    let (app, client) = start().await;
    let launch = app.launch_url(Target::Entry);
    for pending in &mut app.lock().launches {
        pending.expires = Instant::now();
    }

    let response = client.get(&launch).send().await.unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn unknown_launch_link_is_refused() {
    let (app, client) = start().await;
    app.launch_url(Target::Entry);

    let response = client
        .get(url(&app, "abrir/inventado"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn status_launch_goes_to_the_status_page() {
    let (app, client) = start().await;

    let response = client
        .get(app.launch_url(Target::Status))
        .send()
        .await
        .unwrap();

    assert_eq!(location(&response), "/status");
}

#[tokio::test]
async fn session_cookie_is_http_only_and_lax() {
    let (app, client) = start().await;

    let response = client
        .get(app.launch_url(Target::Entry))
        .send()
        .await
        .unwrap();
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();

    assert!(cookie.starts_with(&format!("{SESSION_COOKIE}=")));
    assert!(cookie.contains("; HttpOnly"));
    assert!(cookie.contains("; SameSite=Lax"));
    assert!(cookie.contains("; Path=/"));
    assert!(!cookie.contains("Max-Age") && !cookie.contains("Expires"));
}

#[tokio::test]
async fn a_new_launch_replaces_the_old_cookie() {
    let (app, client) = start().await;
    let old = Browser::open(&app, &client).await;
    let new = Browser::open(&app, &client).await;

    assert_eq!(old.get("").await.status(), StatusCode::FORBIDDEN);
    assert_eq!(new.get("").await.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn another_host_name_is_refused() {
    let (app, client) = start().await;

    let response = client
        .get(app.launch_url(Target::Entry))
        .header(header::HOST, "argos.exemplo.com")
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(response.headers().get(header::SET_COOKIE).is_none());
}

#[tokio::test]
async fn post_from_another_site_is_refused() {
    let (app, client) = start().await;
    app.force_signed_in();
    let browser = Browser::open(&app, &client).await;

    let response = client
        .post(url(&app, "aviso"))
        .header(header::COOKIE, &browser.cookie)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ORIGIN, "https://site-malicioso.exemplo")
        .body("resposta=aceito")
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(app.snapshot().phase(), Phase::Notice);
}

#[tokio::test]
async fn favicon_is_the_app_icon_and_needs_no_cookie() {
    let (app, client) = start().await;

    let response = client.get(url(&app, "icon.svg")).send().await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/svg+xml");
    assert!(response.text().await.unwrap().starts_with("<svg"));
}

#[tokio::test]
async fn responses_carry_the_security_headers() {
    let (app, client) = start().await;

    let refused = client.get(url(&app, "")).send().await.unwrap();
    let launch = client
        .get(app.launch_url(Target::Entry))
        .send()
        .await
        .unwrap();

    for response in [refused, launch] {
        for (name, value) in SECURITY_HEADERS {
            assert_eq!(response.headers()[&name], value, "{name}");
        }
    }
}

#[tokio::test]
async fn signed_out_entry_goes_to_the_keycloak_with_pkce() {
    let (app, client) = start().await;
    let browser = Browser::open(&app, &client).await;

    let entry = browser.get("").await;
    assert_eq!(location(&entry), "/login");

    let login = browser.get("login").await;
    let target = location(&login);
    assert!(
        target.starts_with("http://127.0.0.1:9/realms/argos-test/protocol/openid-connect/auth?")
    );
    assert!(target.contains("code_challenge_method=S256"));
    assert!(target.contains("client_id=argos-client"));
}

#[tokio::test]
async fn callback_without_a_login_in_progress_is_refused() {
    let (app, client) = start().await;

    let response = client
        .get(url(&app, "callback?code=abc&state=xyz"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(app.snapshot().phase(), Phase::SignedOut);
}

#[tokio::test]
async fn callback_with_another_state_is_refused() {
    let (app, client) = start().await;
    Browser::open(&app, &client).await.get("login").await;

    let response = client
        .get(url(&app, "callback?code=abc&state=forjado"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(
        response
            .text()
            .await
            .unwrap()
            .contains("não é desta tentativa")
    );
}

#[tokio::test]
async fn refusing_the_notice_blocks_the_code_page() {
    let (app, client) = start().await;
    app.force_signed_in();
    let browser = Browser::open(&app, &client).await;

    let refused = browser.post("aviso", "resposta=recuso").await;
    assert_eq!(location(&refused), "/aviso");

    let page = browser.get("aviso").await;
    assert!(page.text().await.unwrap().contains("não será enviado"));

    let code = browser.get("codigo").await;
    assert_eq!(location(&code), "/");
    let submit = browser.post("codigo", "codigo=K7M2QX").await;
    assert_eq!(location(&submit), "/");
    assert_eq!(app.snapshot().phase(), Phase::NoticeRefused);
}

#[tokio::test]
async fn full_flow_from_notice_to_waiting() {
    let (app, client) = start().await;
    struct SyntheticSnapshot;
    impl argos_collectors::InitialSnapshotProvider for SyntheticSnapshot {
        fn capture(
            &self,
        ) -> Result<argos_collectors::ComputerSnapshot, argos_collectors::CollectError> {
            Ok(serde_json::from_value(serde_json::json!({"computer_id_hash":"0".repeat(64),"hostname":"SYNTHETIC","windows_user":"90000004","os":"Windows synthetic",
                "initial_state":{"programs":[],"browser_extensions":[],"vscode_extensions":[],"monitors":[],"network":{"interfaces":[]},"proxy":{"enabled":false}}})).unwrap())
        }
    }
    let mock = argos_mock::Mock::new().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mock_router = mock.clone().router();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock_router).await.unwrap();
    });
    let directory = std::env::temp_dir().join(format!("argos-ui-t24-{}", uuid::Uuid::new_v4()));
    let agent = argos_client::agent::Agent::open(
        argos_client::agent::Api::new(&format!("http://{address}/api/v1")).unwrap(),
        &directory,
    )
    .unwrap();
    agent
        .set_token(
            "synthetic-owner",
            argos_client::agent::Secret::new("synthetic-token".into()),
            SystemTime::now() + Duration::from_secs(3600),
        )
        .unwrap();
    app.connect_agent(Arc::clone(&agent), Arc::new(SyntheticSnapshot));
    app.force_signed_in();
    let browser = Browser::open(&app, &client).await;

    let entry = browser.get("").await;
    assert_eq!(location(&entry), "/aviso");

    let accepted = browser.post("aviso", "resposta=aceito").await;
    assert_eq!(location(&accepted), "/codigo");
    assert!(app.snapshot().accepted_at().is_some());

    let invalid = browser.post("codigo", "codigo=K7").await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        invalid
            .text()
            .await
            .unwrap()
            .contains("O código tem 6 caracteres.")
    );

    let valid = browser.post("codigo", "codigo=+k7m2qx+").await;
    assert_eq!(location(&valid), "/status");

    let status = browser.get("status").await;
    let html = status.text().await.unwrap();
    assert!(html.contains("K7M2QX"));
    assert!(html.contains(r#"http-equiv="refresh""#));
    {
        let mut c = mock.control.lock().unwrap();
        c.participation_status = argos_common::ParticipationStatus::Approved;
    }
    agent.heartbeat().await.unwrap();
    let view = agent.view().await.unwrap();
    app.lock().state.apply_protocol(&view);
    assert_eq!(app.snapshot().phase(), Phase::Waiting);
    mock.control.lock().unwrap().session_status = argos_common::SessionStatus::InProgress;
    agent.heartbeat().await.unwrap();
    let view = agent.view().await.unwrap();
    app.lock().state.apply_protocol(&view);
    assert_eq!(app.snapshot().phase(), Phase::InExam);
    server.abort();
}

#[tokio::test]
async fn abandoned_enrollment_request_does_not_lock_the_form() {
    use std::sync::atomic::{AtomicBool, Ordering};
    /// A primeira coleta demora; todas falham, para o teste não depender da API.
    struct SlowOnce(AtomicBool);
    impl argos_collectors::InitialSnapshotProvider for SlowOnce {
        fn capture(
            &self,
        ) -> Result<argos_collectors::ComputerSnapshot, argos_collectors::CollectError> {
            if !self.0.swap(true, Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1500));
            }
            Err(argos_collectors::CollectError("synthetic".into()))
        }
    }
    let (app, client) = start().await;
    let directory = std::env::temp_dir().join(format!("argos-ui-cancel-{}", uuid::Uuid::new_v4()));
    let agent = argos_client::agent::Agent::open(
        argos_client::agent::Api::new("http://127.0.0.1:9/api/v1").unwrap(),
        &directory,
    )
    .unwrap();
    agent
        .set_token(
            "synthetic-owner",
            argos_client::agent::Secret::new("synthetic-token".into()),
            SystemTime::now() + Duration::from_secs(3600),
        )
        .unwrap();
    app.connect_agent(agent, Arc::new(SlowOnce(AtomicBool::new(false))));
    app.force_signed_in();
    let browser = Browser::open(&app, &client).await;
    browser.post("aviso", "resposta=aceito").await;

    // O navegador desiste (recarrega ou fecha a aba) enquanto a coleta ainda corre.
    let abandoned = tokio::time::timeout(
        Duration::from_millis(200),
        browser.post("codigo", "codigo=K7M2QX"),
    )
    .await;
    assert!(abandoned.is_err());
    tokio::time::sleep(Duration::from_millis(300)).await;

    let response = browser.post("codigo", "codigo=K7M2QX").await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(app.snapshot().phase(), Phase::Code);
}
#[tokio::test]
async fn missing_agent_never_creates_a_fake_waiting_enrollment() {
    let (app, client) = start().await;
    app.force_signed_in();
    let browser = Browser::open(&app, &client).await;
    browser.post("aviso", "resposta=aceito").await;
    let response = browser.post("codigo", "codigo=K7M2QX").await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(app.snapshot().phase(), Phase::Code);
}

#[tokio::test]
async fn a_pending_update_blocks_the_enrollment_and_says_why() {
    use argos_client::update::{PENDING_MESSAGE, UpdateGate, UpdateState};
    use argos_common::update::Version;
    let (app, client) = start().await;
    let gate = Arc::new(UpdateGate::checking());
    gate.set(UpdateState::Pending(Version::new(9, 9, 9)));
    app.set_update_gate(Arc::clone(&gate));
    app.force_signed_in();
    let browser = Browser::open(&app, &client).await;
    browser.post("aviso", "resposta=aceito").await;

    // A página do código já avisa, antes de o aluno digitar.
    let page = browser.get("codigo").await.text().await.unwrap();
    assert!(page.contains("O ARGOS está sendo atualizado"));
    let response = browser.post("codigo", "codigo=K7M2QX").await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(response.text().await.unwrap().contains(PENDING_MESSAGE));
    assert_eq!(app.snapshot().phase(), Phase::Code);

    // Sem conseguir procurar, o ingresso segue (P-20): aqui ele para na falta do agente.
    gate.set(UpdateState::Unavailable);
    let page = browser.get("codigo").await.text().await.unwrap();
    assert!(!page.contains("O ARGOS está sendo atualizado"));
    let response = browser.post("codigo", "codigo=K7M2QX").await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        response
            .text()
            .await
            .unwrap()
            .contains("O serviço do cliente não está disponível")
    );
}

#[tokio::test]
async fn unknown_notice_answer_is_a_bad_request() {
    let (app, client) = start().await;
    app.force_signed_in();
    let browser = Browser::open(&app, &client).await;

    let response = browser.post("aviso", "resposta=talvez").await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(app.snapshot().phase(), Phase::Notice);
}

#[test]
fn secrets_are_compared_whole() {
    assert!(same_secret("abc", "abc"));
    assert!(!same_secret("abc", "abd"));
    assert!(!same_secret("abc", "abcd"));
    assert!(!same_secret("", "a"));
}

#[tokio::test]
async fn leave_page_is_only_for_an_exam_in_progress() {
    let (app, client) = start().await;
    app.force_signed_in();
    let browser = Browser::open(&app, &client).await;

    let page = browser.get("sair").await;
    assert_eq!(page.status(), StatusCode::SEE_OTHER);
    let answer = browser.post("sair", "resposta=sair").await;
    assert_eq!(answer.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn leave_without_confirmation_from_the_api_says_monitoring_goes_on() {
    let (app, client) = start().await;
    {
        let mut inner = app.lock();
        inner.state.signed_in();
        inner.state.accept_notice(SystemTime::UNIX_EPOCH).unwrap();
        inner.state.submit_code("K7M2QX").unwrap();
        inner.state.approved().unwrap();
    }
    let browser = Browser::open(&app, &client).await;

    let page = browser.get("sair").await;
    assert_eq!(page.status(), StatusCode::OK);
    assert!(
        page.text()
            .await
            .unwrap()
            .contains("Sair da sessão antes do fim?")
    );
    assert_eq!(
        browser.post("sair", "resposta=outra").await.status(),
        StatusCode::BAD_REQUEST
    );
    // Sem o núcleo do cliente, nada confirma a saída: a prova segue.
    let answer = browser.post("sair", "resposta=sair").await;
    assert_eq!(answer.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        answer
            .text()
            .await
            .unwrap()
            .contains("O monitoramento continua")
    );
    assert!(app.snapshot().can_leave());
    assert!(!app.lock().leaving);
}
