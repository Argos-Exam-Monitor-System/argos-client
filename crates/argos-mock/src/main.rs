//! Servidor de mentira que finge ser a API do ARGOS, para testar o cliente
//! sem o backend. Por enquanto só responde se está vivo; as rotas do
//! contrato (ingresso, heartbeat, eventos) entram na T24.

use axum::{Router, routing::get};

const ADDRESS: &str = "127.0.0.1:8090";

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let app = Router::new().route("/health", get(health));

    let listener = tokio::net::TcpListener::bind(ADDRESS).await?;
    println!("argos-mock ouvindo em http://{ADDRESS}");

    axum::serve(listener, app).await
}

/// GET /health: responde "ok" se o servidor está de pé.
async fn health() -> &'static str {
    "ok"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn health_answers_ok() {
        assert_eq!(health().await, "ok");
    }
}
