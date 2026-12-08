//! Servidor de mentira que finge ser a API do ARGOS, para testar o cliente
//! sem o backend. Somente fixtures públicas; modos de falha pertencem ao teste.

const ADDRESS: &str = "127.0.0.1:8090";

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let mock = argos_mock::Mock::new().map_err(std::io::Error::other)?;
    {
        let mut control = mock
            .control
            .lock()
            .map_err(|_| std::io::Error::other("estado indisponível"))?;
        for argument in std::env::args().skip(1) {
            match argument.as_str() {
                "--approved" => {
                    control.session_status = argos_common::SessionStatus::InProgress;
                    control.participation_status = argos_common::ParticipationStatus::Approved;
                }
                "--429" => control.mode = argos_mock::Mode::RateLimit,
                "--503" => control.mode = argos_mock::Mode::Unavailable,
                "--ambiguous" => control.mode = argos_mock::Mode::MalformedConfirmation,
                _ => return Err(std::io::Error::other("argumento do mock inválido")),
            }
        }
    }
    let app = mock.router();

    let listener = tokio::net::TcpListener::bind(ADDRESS).await?;
    println!("argos-mock ouvindo em http://{ADDRESS}");

    axum::serve(listener, app).await
}

/// GET /health: responde "ok" se o servidor está de pé.
#[cfg(test)]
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
