//! Rotas das páginas: entrada, login e retorno do Keycloak, aviso, código e status.

use std::sync::Arc;
use std::time::SystemTime;

use axum::Router;
use axum::extract::{Form, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use serde::Deserialize;

use super::{App, BASE, ICON_PATH, pages};
use crate::login::{CALLBACK_PATH, LoginError};
use crate::session::{Phase, SubmitCodeError};

/// Rotas das páginas, do favicon e do retorno do login.
pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route(BASE, get(entry))
        .route("/login", get(start_login))
        .route("/aviso", get(show_notice).post(answer_notice))
        .route("/codigo", get(show_code).post(submit_code))
        .route("/status", get(show_status))
        .route(ICON_PATH, get(app_icon))
        .route(CALLBACK_PATH, get(callback))
}

async fn entry(State(app): State<Arc<App>>) -> Response {
    let state = app.snapshot();
    if state.login_expired() {
        return app.go("login");
    }
    match state.phase() {
        Phase::SignedOut => app.go("login"),
        Phase::Notice | Phase::NoticeRefused => app.go("aviso"),
        Phase::Code => app.go("codigo"),
        Phase::Waiting | Phase::InExam => app.go("status"),
    }
}

async fn start_login(State(app): State<Arc<App>>) -> Response {
    let mut inner = app.lock();
    let signed_in = inner.state.phase() != Phase::SignedOut && !inner.state.login_expired();
    if signed_in {
        drop(inner);
        return app.go("");
    }
    let pending = app.login.start();
    let url = pending.url().to_string();
    inner.pending = Some(pending);
    Redirect::to(&url).into_response()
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
    let pending = app.lock().pending.take();
    let Some(pending) = pending else {
        return fail(
            StatusCode::BAD_REQUEST,
            "Este retorno de login não é mais válido. Comece o login de novo.",
        );
    };
    match pending.finish(&app.login, &app.http, &code, &state).await {
        Ok(tokens) => {
            app.store_tokens(tokens);
            app.go("")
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
    app.page(&inner, |ctx| pages::code(ctx, "", None))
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
