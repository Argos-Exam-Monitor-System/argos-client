//! Rotas das páginas: entrada, login e retorno do Keycloak, aviso, código e status.

use std::sync::Arc;
use std::time::SystemTime;

use axum::Router;
use axum::extract::{Form, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use serde::Deserialize;

use super::{App, BASE, ICON_PATH, pages};
use crate::login::{CALLBACK_PATH, LoginError};
use crate::session::{Phase, SubmitCodeError};

/// Rotas das páginas, do favicon e do retorno do login.
pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route(BASE, get(entry))
        .route("/login", get(start_login))
        .route("/deslogar", post(sign_out))
        .route("/desconectado", get(signed_out))
        .route("/aviso", get(show_notice).post(answer_notice))
        .route("/codigo", get(show_code).post(submit_code))
        .route("/status", get(show_status))
        .route("/sair", get(show_leave).post(confirm_leave))
        .route(ICON_PATH, get(app_icon))
        .route(CALLBACK_PATH, get(callback))
}

async fn entry(State(app): State<Arc<App>>) -> Response {
    let state = app.snapshot();
    if state.login_expired() {
        return app.go("login");
    }
    match state.phase() {
        Phase::SignedOut => app.go(if app.lock().signed_out {
            "desconectado"
        } else {
            "login"
        }),
        Phase::Notice | Phase::NoticeRefused => app.go("aviso"),
        Phase::Code => app.go("codigo"),
        Phase::Waiting | Phase::InExam => app.go("status"),
    }
}

async fn start_login(State(app): State<Arc<App>>) -> Response {
    let mut inner = app.lock();
    if inner.signing_out {
        drop(inner);
        return app.go("desconectado");
    }
    let signed_in = inner.state.phase() != Phase::SignedOut && !inner.state.login_expired();
    if signed_in {
        drop(inner);
        return app.go("");
    }
    let pending = if inner.signed_out {
        app.login.start_interactive(true)
    } else {
        app.login.start()
    };
    let url = pending.url().to_string();
    inner.pending = Some(pending);
    inner.auth_generation = uuid::Uuid::new_v4();
    Redirect::to(&url).into_response()
}

async fn signed_out(State(app): State<Arc<App>>) -> Response {
    let inner = app.lock();
    if !inner.signed_out {
        drop(inner);
        return app.go("");
    }
    let message = if inner.signing_out {
        "A saída está em andamento. Aguarde e atualize esta página."
    } else if inner.revoke_failed {
        "Você saiu deste cliente. Não foi possível confirmar a revogação do login no servidor. Ao entrar novamente, escolha a conta correta."
    } else {
        "Você saiu deste cliente. Para continuar, entre com a conta que deseja usar. A sessão do SUAP pode continuar aberta no navegador."
    };
    app.page(&inner, |ctx| {
        pages::message(
            ctx,
            Phase::SignedOut,
            "Você deslogou do ARGOS",
            message,
            (!inner.signing_out).then_some(("/login", "Entrar com outra conta")),
        )
    })
    .into_response()
}

async fn sign_out(State(app): State<Arc<App>>) -> Response {
    let _change = app.auth_change.lock().await;
    {
        let mut inner = app.lock();
        if inner.signed_out && inner.state.phase() == Phase::SignedOut {
            drop(inner);
            return app.go("desconectado");
        }
        if inner.enrolling
            || inner.leaving
            || inner.signing_out
            || !matches!(
                inner.state.phase(),
                Phase::Notice | Phase::NoticeRefused | Phase::Code
            )
        {
            return logout_refused(&app, &inner);
        }
        inner.signing_out = true;
    }
    let _signing_out = SigningOutGuard(Arc::clone(&app));
    if let Some(backend) = app.backend()
        && backend.agent.sign_out_if_idle().await.is_err()
    {
        let mut inner = app.lock();
        inner.signing_out = false;
        return logout_refused(&app, &inner);
    }
    // Não aguardar rede antes de invalidar o login e suas tentativas antigas.
    let tokens = {
        let mut inner = app.lock();
        inner.auth_generation = uuid::Uuid::new_v4();
        inner.pending = None;
        inner.identity = None;
        inner.state = crate::session::ClientState::new();
        inner.signed_out = true;
        inner.revoke_failed = true;
        app.link.clear_token();
        inner.tokens.take()
    };
    let revoked = match tokens {
        Some(tokens) => app.login.revoke(&app.http, &tokens).await,
        None => true,
    };
    {
        let mut inner = app.lock();
        inner.signing_out = false;
        inner.revoke_failed = !revoked;
    }
    app.go("desconectado")
}

/// Uma requisição cancelada não deixa a interface bloqueada em “saída em andamento”.
struct SigningOutGuard(Arc<App>);
impl Drop for SigningOutGuard {
    fn drop(&mut self) {
        self.0.lock().signing_out = false;
    }
}

fn logout_refused(app: &App, inner: &super::Inner) -> Response {
    (StatusCode::CONFLICT, app.page(inner, |ctx| pages::message(ctx, inner.state.phase(),
        "Não é possível deslogar agora", "Há um ingresso, uma participação ou dados pendentes. Conclua a participação e a sincronização antes de trocar de conta.", Some(("/", "Voltar"))))).into_response()
}

#[derive(Deserialize)]
struct CallbackParams {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

async fn callback(State(app): State<Arc<App>>, Query(params): Query<CallbackParams>) -> Response {
    let retry = (format!("{BASE}login"), "Tentar de novo");
    let fail = |status: StatusCode, text: &str| {
        let inner = app.lock();
        let html = app.page(&inner, |ctx| {
            pages::message(
                ctx,
                Phase::SignedOut,
                "O login não foi concluído",
                text,
                Some((&retry.0, retry.1)),
            )
        });
        (status, html).into_response()
    };

    if params.error.is_some() {
        return fail(
            StatusCode::BAD_REQUEST,
            "O SUAP não confirmou o login. Tente de novo.",
        );
    }
    let (Some(code), Some(state)) = (params.code, params.state) else {
        return fail(
            StatusCode::BAD_REQUEST,
            "O retorno do login veio incompleto.",
        );
    };
    // Em duas linhas para soltar o mutex antes do `else`, que trava de novo em `fail`.
    let (pending, generation) = {
        let mut inner = app.lock();
        (inner.pending.take(), inner.auth_generation)
    };
    let Some(pending) = pending else {
        return fail(
            StatusCode::BAD_REQUEST,
            "Este retorno de login não é mais válido. Comece o login de novo.",
        );
    };
    match pending.finish(&app.login, &app.http, &code, &state).await {
        Ok(tokens) => {
            let _change = app.auth_change.lock().await;
            if app.store_tokens(tokens, generation) {
                app.go("")
            } else {
                app.go("desconectado")
            }
        }
        Err(LoginError::StateMismatch) => fail(
            StatusCode::BAD_REQUEST,
            "Este retorno de login não é desta tentativa. Comece o login de novo.",
        ),
        Err(error) => {
            eprintln!("ARGOS: {error}");
            fail(
                StatusCode::BAD_GATEWAY,
                "Não foi possível falar com o servidor de login. Confira a rede e tente de novo.",
            )
        }
    }
}

async fn show_notice(State(app): State<Arc<App>>) -> Response {
    let inner = app.lock();
    match inner.state.phase() {
        Phase::Notice => app
            .page(&inner, |ctx| pages::notice(ctx, false))
            .into_response(),
        Phase::NoticeRefused => app
            .page(&inner, |ctx| pages::notice(ctx, true))
            .into_response(),
        _ => app.go(""),
    }
}

#[derive(Deserialize)]
struct NoticeForm {
    resposta: String,
}

async fn answer_notice(State(app): State<Arc<App>>, Form(form): Form<NoticeForm>) -> Response {
    let mut inner = app.lock();
    let result = match form.resposta.as_str() {
        "aceito" => inner
            .state
            .accept_notice(SystemTime::now())
            .map(|()| "codigo"),
        "recuso" => inner.state.refuse_notice().map(|()| "aviso"),
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    drop(inner);
    app.go(result.unwrap_or(""))
}

async fn show_code(State(app): State<Arc<App>>) -> Response {
    let mut inner = app.lock();
    inner.state.request_new_session();
    if inner.state.phase() != Phase::Code {
        drop(inner);
        return app.go("");
    }
    // Com a versão nova já encontrada, avisa antes de o aluno digitar o código (D-04).
    let gate = app.update_gate();
    let message = gate
        .blocks_enrollment(gate.current())
        .then_some(argos_client::update::PENDING_MESSAGE);
    app.page(&inner, |ctx| pages::code(ctx, "", message))
        .into_response()
}

#[derive(Deserialize)]
struct CodeForm {
    codigo: String,
}

/// Marca o fim de um pedido de ingresso, inclusive quando o handler é cancelado.
struct EnrollingGuard(Arc<App>);
impl Drop for EnrollingGuard {
    fn drop(&mut self) {
        self.0.lock().enrolling = false;
    }
}

async fn submit_code(State(app): State<Arc<App>>, Form(form): Form<CodeForm>) -> Response {
    let (code, accepted) = {
        let mut inner = app.lock();
        if inner.signing_out {
            drop(inner);
            return app.go("desconectado");
        }
        match inner.state.validate_enrollment_code(&form.codigo) {
            Ok(code) => {
                if inner.enrolling {
                    let message = "Já há um pedido de ingresso em andamento. Aguarde a resposta.";
                    return (
                        StatusCode::CONFLICT,
                        app.page(&inner, |ctx| pages::code(ctx, &form.codigo, Some(message))),
                    )
                        .into_response();
                }
                let Some(accepted) = inner.state.accepted_at() else {
                    return app.go("");
                };
                inner.enrolling = true;
                (code, accepted)
            }
            Err(SubmitCodeError::InvalidCode(error)) => {
                let message = error.to_string();
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    app.page(&inner, |ctx| pages::code(ctx, &form.codigo, Some(&message))),
                )
                    .into_response();
            }
            Err(_) => {
                return app.go("");
            }
        }
    };
    // Se o navegador desistir do pedido, este handler é cancelado no meio da espera:
    // a guarda libera o ingresso mesmo assim, em vez de deixá-lo travado até reiniciar.
    let enrolling = EnrollingGuard(Arc::clone(&app));
    let result=async{
        // Atualização pendente trava o ingresso; a procura que não termina, não (D-04, P-20).
        let gate=app.update_gate();
        if gate.blocks_enrollment(gate.settled(argos_client::update::CHECK_TIMEOUT).await){
            return Err(argos_client::update::PENDING_MESSAGE);
        }
        let backend=app.backend().ok_or("O serviço do cliente não está disponível. Confira a configuração e tente novamente.")?;
        let owner=backend.agent.owner_key().map_err(|_|"Entre novamente antes de solicitar o ingresso.")?;
        let snapshot=tokio::task::spawn_blocking(move||backend.snapshot.capture()).await.map_err(|_|"Não foi possível obter a situação inicial do computador.")?
            .map_err(|_|"Não foi possível obter a situação inicial completa. Tente novamente.")?;
        let request=argos_common::EnrollmentRequest{code,notice_accepted_at:accepted.into(),computer_id_hash:snapshot.computer_id_hash,
            hostname:snapshot.hostname,windows_user:snapshot.windows_user,os:snapshot.os,initial_state:snapshot.initial_state};
        match backend.agent.enroll_for(&request,&owner).await{
            Ok(_)=>Ok(()),
            Err(argos_client::agent::AgentError::Api(error))if error.status==422=>Err("Código de ingresso inválido."),
            Err(argos_client::agent::AgentError::Login)=>Err("Entre novamente antes de solicitar o ingresso."),
            Err(argos_client::agent::AgentError::Updating)=>Err(argos_client::update::PENDING_MESSAGE),
            Err(argos_client::agent::AgentError::UpdateProtection)=>Err("Não foi possível proteger a sessão contra atualizações. Solicite a reinstalação do ARGOS."),
            Err(_)=>Err("Não foi possível enviar o pedido de ingresso. Confira a conexão e tente novamente."),
        }
    }.await;
    drop(enrolling);
    let mut inner = app.lock();
    if let Err(message) = result {
        let status = if message == "Código de ingresso inválido." {
            StatusCode::UNPROCESSABLE_ENTITY
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        return (
            status,
            app.page(&inner, |ctx| pages::code(ctx, &form.codigo, Some(message))),
        )
            .into_response();
    }
    match inner.state.submit_code(&form.codigo) {
        Ok(()) => {
            drop(inner);
            app.go("status")
        }
        Err(SubmitCodeError::InvalidCode(error)) => {
            let message = error.to_string();
            let html = app.page(&inner, |ctx| pages::code(ctx, &form.codigo, Some(&message)));
            (StatusCode::UNPROCESSABLE_ENTITY, html).into_response()
        }
        Err(SubmitCodeError::WrongPhase(_)) => {
            drop(inner);
            app.go("")
        }
    }
}

/// Ícone de app do logo kit, usado como favicon das páginas.
const APP_ICON_SVG: &str = include_str!("../../templates/brand/argos-app-icon.svg");

async fn app_icon() -> Response {
    ([(header::CONTENT_TYPE, "image/svg+xml")], APP_ICON_SVG).into_response()
}

async fn show_status(State(app): State<Arc<App>>) -> Response {
    let inner = app.lock();
    let phase = inner.state.phase();
    if !matches!(phase, Phase::Waiting | Phase::InExam) {
        drop(inner);
        return app.go("");
    }
    let code = inner.state.session_code().map(|c| c.as_str().to_string());
    app.page(&inner, |ctx| {
        pages::status_runtime(
            ctx,
            phase,
            code.as_deref(),
            inner.state.runtime_message(),
            inner.state.runtime_terminal(),
            inner.state.runtime_can_reenter(),
        )
    })
    .into_response()
}

async fn show_leave(State(app): State<Arc<App>>) -> Response {
    let inner = app.lock();
    if !inner.state.can_leave() {
        drop(inner);
        return app.go("");
    }
    app.page(&inner, pages::leave).into_response()
}

#[derive(Deserialize)]
struct LeaveForm {
    resposta: String,
}

/// Marca o fim de um "Sair da sessão", inclusive quando o handler é cancelado.
struct LeavingGuard(Arc<App>);
impl Drop for LeavingGuard {
    fn drop(&mut self) {
        self.0.lock().leaving = false;
    }
}

/// Envia os pendentes e pede a saída à API (`PT-PD-05`, SPEC-015, 7.1). Só a
/// confirmação da API para o monitoramento; sem ela, a página diz que ele continua.
async fn confirm_leave(State(app): State<Arc<App>>, Form(form): Form<LeaveForm>) -> Response {
    if form.resposta != "sair" {
        return StatusCode::BAD_REQUEST.into_response();
    }
    {
        let mut inner = app.lock();
        if !inner.state.can_leave() {
            drop(inner);
            return app.go("");
        }
        if inner.leaving {
            let html = app.page(&inner, |ctx| {
                pages::message(
                    ctx,
                    Phase::InExam,
                    "Saída em andamento",
                    "O ARGOS já está enviando o que falta e pedindo a saída. Aguarde a resposta na outra aba.",
                    None,
                )
            });
            return (StatusCode::CONFLICT, html).into_response();
        }
        inner.leaving = true;
    }
    let leaving = LeavingGuard(Arc::clone(&app));
    let result = match app.backend() {
        Some(backend) => backend.agent.leave().await,
        None => Err(argos_client::agent::AgentError::Unauthorized),
    };
    drop(leaving);
    let status_link = (format!("{BASE}status"), "Ver status");
    let login_link = (format!("{BASE}login"), "Entrar de novo");
    let (status, title, text, link) = match result {
        Ok(()) => (
            StatusCode::OK,
            "Participação encerrada",
            "Você saiu da sessão, e o ARGOS parou de monitorar este computador. Para voltar à prova, peça ingresso de novo pelo ícone do ARGOS.",
            &status_link,
        ),
        Err(argos_client::agent::AgentError::Login) => (
            StatusCode::UNAUTHORIZED,
            "Entre de novo para sair",
            "Seu login venceu. Entre de novo e use “Sair da sessão” outra vez. Enquanto isso, o monitoramento continua.",
            &login_link,
        ),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Não foi possível sair agora",
            "O servidor não confirmou a saída, por falta de conexão ou outra falha. O monitoramento continua; tente de novo pelo ícone do ARGOS quando a rede voltar.",
            &status_link,
        ),
    };
    let inner = app.lock();
    let phase = inner.state.phase();
    let html = app.page(&inner, |ctx| {
        pages::message(ctx, phase, title, text, Some((&link.0, link.1)))
    });
    (status, html).into_response()
}
