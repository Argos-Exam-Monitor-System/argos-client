//! Login OIDC do aluno: Authorization Code com PKCE no navegador do sistema (T10).
//!
//! O client é o `argos-client` do realm (T02): público, PKCE S256, retorno em
//! `http://127.0.0.1:{porta livre}`. Os tokens ficam só em memória (PT-PD-14);
//! nada deste módulo grava em disco.

use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use oauth2::basic::{BasicClient, BasicErrorResponseType};
use oauth2::{
    AccessToken, AsyncHttpClient, AuthUrl, AuthorizationCode, ClientId, CsrfToken, EndpointNotSet,
    EndpointSet, HttpRequest, HttpResponse, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl,
    RefreshToken, RequestTokenError, Scope, StandardErrorResponse, TokenResponse, TokenUrl,
};
use serde::Deserialize;

/// Client público do realm usado pelo cliente (T02).
pub const CLIENT_ID: &str = "argos-client";
/// Caminho do servidor local que recebe o retorno do login.
pub const CALLBACK_PATH: &str = "/callback";

type OidcClient =
    BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>;

/// Por que o login não terminou.
#[derive(Debug, thiserror::Error)]
pub enum LoginError {
    #[error("endereço do Keycloak inválido: {0}")]
    BadUrl(#[from] oauth2::url::ParseError),
    #[error("o Keycloak precisa de HTTPS fora desta máquina: {0}")]
    InsecureIssuer(String),
    #[error("o retorno do login não é desta tentativa (state diferente)")]
    StateMismatch,
    #[error("o Keycloak recusou o login: {0}")]
    Denied(String),
    #[error("falha ao falar com o Keycloak: {0}")]
    Request(String),
}

/// Onde fica o Keycloak e para onde ele devolve o aluno.
#[derive(Debug, Clone)]
pub struct LoginConfig {
    client: OidcClient,
    revoke_url: String,
}

impl LoginConfig {
    /// `issuer` é a URL do realm (sem barra no fim); `redirect` é a do servidor local,
    /// por exemplo `http://127.0.0.1:52344/callback`. Usa as rotas padrão do Keycloak.
    ///
    /// O emissor tem de ser HTTPS, para o token não trafegar sem TLS. A exceção é o
    /// Keycloak local do desenvolvimento (`localhost`, `127.0.0.1` ou `::1`).
    pub fn new(issuer: &str, redirect: &str) -> Result<Self, LoginError> {
        let issuer = issuer.trim_end_matches('/');
        require_https_or_loopback(issuer)?;
        let client = BasicClient::new(ClientId::new(CLIENT_ID.to_string()))
            .set_auth_uri(AuthUrl::new(format!(
                "{issuer}/protocol/openid-connect/auth"
            ))?)
            .set_token_uri(TokenUrl::new(format!(
                "{issuer}/protocol/openid-connect/token"
            ))?)
            .set_redirect_uri(RedirectUrl::new(redirect.to_string())?);
        Ok(Self {
            client,
            revoke_url: format!("{issuer}/protocol/openid-connect/revoke"),
        })
    }

    /// Começa um login: gera o `state` e o PKCE e devolve a URL para abrir no navegador.
    pub fn start(&self) -> PendingLogin {
        self.start_interactive(false)
    }

    pub fn start_interactive(&self, force_login: bool) -> PendingLogin {
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let request = self
            .client
            .authorize_url(CsrfToken::new_random)
            .add_scope(Scope::new("openid".to_string()))
            .set_pkce_challenge(challenge);
        let (url, state) = if force_login {
            request.add_extra_param("prompt", "login").url()
        } else {
            request.url()
        };
        PendingLogin {
            url: url.to_string(),
            state,
            verifier,
        }
    }

    /// Revogação OAuth2 padrão; segredos só no corpo, nunca na URL ou nos erros.
    pub async fn revoke(&self, http: &Http, tokens: &Tokens) -> bool {
        let Some(refresh) = &tokens.refresh else {
            return true;
        };
        let body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("client_id", CLIENT_ID)
            .append_pair("token_type_hint", "refresh_token")
            .append_pair("token", refresh.secret())
            .finish();
        http.0
            .post(&self.revoke_url)
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(body)
            .send()
            .await
            .is_ok_and(|response| response.status().is_success())
    }

    /// Troca o refresh token por tokens novos. Falhou: o token venceu e não renovou (PT-PD-14).
    pub async fn refresh(&self, http: &Http, tokens: &Tokens) -> Result<Tokens, LoginError> {
        let refresh = tokens
            .refresh
            .as_ref()
            .ok_or_else(|| LoginError::Denied("sem refresh token".to_string()))?;
        let response = self
            .client
            .exchange_refresh_token(refresh)
            .request_async(http)
            .await
            .map_err(request_error)?;
        Ok(Tokens::from_response(&response, SystemTime::now()))
    }
}

/// Recusa emissor em HTTP, a não ser que aponte para esta própria máquina.
fn require_https_or_loopback(issuer: &str) -> Result<(), LoginError> {
    let url = oauth2::url::Url::parse(issuer)?;
    let loopback = match url.host() {
        Some(oauth2::url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(oauth2::url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(oauth2::url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    match url.scheme() {
        "https" => Ok(()),
        "http" if loopback => Ok(()),
        _ => Err(LoginError::InsecureIssuer(issuer.to_string())),
    }
}

/// Login em andamento: o aluno está no navegador e ainda não voltou.
#[derive(Debug)]
pub struct PendingLogin {
    url: String,
    state: CsrfToken,
    verifier: PkceCodeVerifier,
}

impl PendingLogin {
    /// URL do Keycloak para abrir no navegador do sistema.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Confere o `state` do retorno e troca o `code` pelos tokens, com o verificador PKCE.
    pub async fn finish(
        self,
        config: &LoginConfig,
        http: &Http,
        code: &str,
        state: &str,
    ) -> Result<Tokens, LoginError> {
        if state != self.state.secret() {
            return Err(LoginError::StateMismatch);
        }
        let response = config
            .client
            .exchange_code(AuthorizationCode::new(code.to_string()))
            .set_pkce_verifier(self.verifier)
            .request_async(http)
            .await
            .map_err(request_error)?;
        Ok(Tokens::from_response(&response, SystemTime::now()))
    }
}

/// Tokens do aluno, só em memória. O `Debug` dos tipos do `oauth2` esconde os valores.
#[derive(Debug, Clone)]
pub struct Tokens {
    access: AccessToken,
    refresh: Option<RefreshToken>,
    expires_at: SystemTime,
}

impl Tokens {
    /// Chave de roteamento local; nunca autoriza coleta. A API valida o JWT no heartbeat.
    pub fn owner_key(&self) -> Option<String> {
        use sha2::{Digest, Sha256};
        let payload = self.access.secret().split('.').nth(1)?;
        let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
        let claims: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        let issuer = claims.get("iss")?.as_str()?;
        let subject = claims.get("sub")?.as_str()?;
        if issuer.is_empty() || subject.is_empty() {
            return None;
        }
        Some(hex::encode(Sha256::digest(
            format!("{issuer}\n{subject}").as_bytes(),
        )))
    }
    fn from_response(response: &impl TokenResponse, now: SystemTime) -> Self {
        // Sem `expires_in`, vale o do realm para o argos-client (5 h, PT-PD-14).
        let lifetime = response
            .expires_in()
            .unwrap_or(Duration::from_secs(5 * 60 * 60));
        Self {
            access: response.access_token().clone(),
            refresh: response.refresh_token().cloned(),
            expires_at: now + lifetime,
        }
    }

    pub fn access_token(&self) -> &AccessToken {
        &self.access
    }

    pub fn expires_at(&self) -> SystemTime {
        self.expires_at
    }

    /// Hora de renovar: falta menos de `margin` para vencer.
    pub fn needs_refresh(&self, now: SystemTime, margin: Duration) -> bool {
        self.expires_at
            .duration_since(now)
            .map_or(true, |left| left <= margin)
    }

    /// Nome e matrícula para mostrar nas páginas.
    pub fn identity(&self) -> Option<Identity> {
        Identity::from_access_token(self.access.secret())
    }
}

/// Quem entrou, para mostrar "Nome · matrícula" nas páginas. Lido do access token
/// sem conferir a assinatura: serve só para exibir; quem confere o token é a API.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Identity {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub preferred_username: Option<String>,
    #[serde(default)]
    pub matricula: Option<String>,
}

impl Identity {
    fn from_access_token(token: &str) -> Option<Self> {
        let payload = token.split('.').nth(1)?;
        let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Nome para exibir: o nome completo, ou o usuário quando o realm não tem nome.
    pub fn display_name(&self) -> &str {
        self.name
            .as_deref()
            .or(self.preferred_username.as_deref())
            .unwrap_or("Participante")
    }
}

type TokenError = RequestTokenError<HttpError, StandardErrorResponse<BasicErrorResponseType>>;

fn request_error(error: TokenError) -> LoginError {
    match error {
        RequestTokenError::ServerResponse(response) => {
            LoginError::Denied(response.error().to_string())
        }
        other => LoginError::Request(other.to_string()),
    }
}

/// Cliente HTTP do login: o `reqwest` do workspace ligado ao `oauth2`.
/// Não segue redirecionamentos, como pede a documentação do `oauth2`.
#[derive(Debug, Clone)]
pub struct Http(reqwest::Client);

/// Falha de rede ou de montagem da resposta HTTP.
#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error(transparent)]
    Reqwest(#[from] reqwest::Error),
    #[error(transparent)]
    Http(#[from] oauth2::http::Error),
}

impl Http {
    pub fn new() -> Result<Self, HttpError> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Self(client))
    }
}

impl<'c> AsyncHttpClient<'c> for Http {
    type Error = HttpError;
    type Future = Pin<Box<dyn Future<Output = Result<HttpResponse, HttpError>> + Send + 'c>>;

    fn call(&'c self, request: HttpRequest) -> Self::Future {
        Box::pin(async move {
            let (parts, body) = request.into_parts();
            let response = self
                .0
                .request(parts.method, parts.uri.to_string())
                .headers(parts.headers)
                .body(body)
                .send()
                .await?;
            let mut builder = oauth2::http::Response::builder().status(response.status());
            for (name, value) in response.headers() {
                builder = builder.header(name, value);
            }
            let body = response.bytes().await?.to_vec();
            Ok(builder.body(body)?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REDIRECT: &str = "http://127.0.0.1:52344/callback";

    fn config() -> LoginConfig {
        LoginConfig::new("http://localhost:8081/realms/argos-dev/", REDIRECT).unwrap()
    }

    fn query(url: &str) -> Vec<(String, String)> {
        oauth2::url::Url::parse(url)
            .unwrap()
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    }

    fn param<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
        pairs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn auth_url_uses_the_realm_route_pkce_s256_and_the_local_redirect() {
        let login = config().start();
        let pairs = query(login.url());

        assert!(
            login.url().starts_with(
                "http://localhost:8081/realms/argos-dev/protocol/openid-connect/auth?"
            )
        );
        assert_eq!(param(&pairs, "response_type"), Some("code"));
        assert_eq!(param(&pairs, "client_id"), Some("argos-client"));
        assert_eq!(param(&pairs, "redirect_uri"), Some(REDIRECT));
        assert_eq!(param(&pairs, "scope"), Some("openid"));
        assert_eq!(param(&pairs, "code_challenge_method"), Some("S256"));
        assert!(param(&pairs, "code_challenge").is_some_and(|c| c.len() == 43));
        assert_eq!(param(&pairs, "state"), Some(login.state.secret().as_str()));
    }

    #[test]
    fn each_login_has_its_own_state_and_challenge() {
        let config = config();
        let a = query(config.start().url());
        let b = query(config.start().url());

        assert_ne!(param(&a, "state"), param(&b, "state"));
        assert_ne!(param(&a, "code_challenge"), param(&b, "code_challenge"));
    }

    #[test]
    fn https_issuer_is_accepted() {
        assert!(
            LoginConfig::new("https://argos.exemplo.edu.br/auth/realms/argos", REDIRECT).is_ok()
        );
    }

    #[test]
    fn http_issuer_is_accepted_only_on_this_machine() {
        for local in [
            "http://localhost:8081/realms/argos-dev",
            "http://LOCALHOST:8081/realms/argos-dev",
            "http://127.0.0.1:8081/realms/argos-dev",
            "http://[::1]:8081/realms/argos-dev",
        ] {
            assert!(LoginConfig::new(local, REDIRECT).is_ok(), "{local}");
        }
        for remote in [
            "http://argos.exemplo.edu.br/auth/realms/argos",
            "http://10.0.0.5:8081/realms/argos",
            "http://localhost.exemplo.com/realms/argos",
            "ftp://localhost/realms/argos",
        ] {
            assert!(
                matches!(
                    LoginConfig::new(remote, REDIRECT),
                    Err(LoginError::InsecureIssuer(_))
                ),
                "{remote}"
            );
        }
    }

    #[test]
    fn bad_issuer_is_an_error() {
        assert!(matches!(
            LoginConfig::new("não é url", REDIRECT),
            Err(LoginError::BadUrl(_))
        ));
    }

    #[tokio::test]
    async fn wrong_state_is_rejected_before_calling_the_keycloak() {
        let config = config();
        let login = config.start();
        let http = Http::new().unwrap();

        let result = login.finish(&config, &http, "code", "outro-state").await;

        assert!(matches!(result, Err(LoginError::StateMismatch)));
    }

    fn tokens_expiring_at(expires_at: SystemTime, access: &str) -> Tokens {
        Tokens {
            access: AccessToken::new(access.to_string()),
            refresh: None,
            expires_at,
        }
    }

    #[test]
    fn refresh_is_due_inside_the_margin_or_after_expiry() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        let margin = Duration::from_secs(60);

        assert!(
            !tokens_expiring_at(now + Duration::from_secs(120), "x").needs_refresh(now, margin)
        );
        assert!(tokens_expiring_at(now + Duration::from_secs(30), "x").needs_refresh(now, margin));
        assert!(tokens_expiring_at(now - Duration::from_secs(1), "x").needs_refresh(now, margin));
    }

    #[test]
    fn debug_does_not_show_the_token() {
        let tokens = tokens_expiring_at(SystemTime::UNIX_EPOCH, "segredo-do-token");

        assert!(!format!("{tokens:?}").contains("segredo-do-token"));
    }

    fn fake_jwt(claims: &str) -> String {
        format!("e30.{}.assinatura", URL_SAFE_NO_PAD.encode(claims))
    }

    #[test]
    fn identity_reads_name_and_matricula_from_the_access_token() {
        let token = fake_jwt(
            r#"{"name":"Participante Um","preferred_username":"participante-1","matricula":"20231014"}"#,
        );

        let identity = Identity::from_access_token(&token).unwrap();

        assert_eq!(identity.display_name(), "Participante Um");
        assert_eq!(identity.matricula.as_deref(), Some("20231014"));
    }

    #[test]
    fn identity_falls_back_to_the_username() {
        let identity =
            Identity::from_access_token(&fake_jwt(r#"{"preferred_username":"participante-1"}"#))
                .unwrap();

        assert_eq!(identity.display_name(), "participante-1");
        assert_eq!(identity.matricula, None);
    }

    #[test]
    fn identity_of_a_malformed_token_is_none() {
        assert_eq!(Identity::from_access_token("sem-pontos"), None);
        assert_eq!(Identity::from_access_token("a.@@@.c"), None);
    }
}
