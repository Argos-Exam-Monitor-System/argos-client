//! Procura de atualização no login e trava do ingresso (SPEC-015, D-04, P-20).
//!
//! O cliente procura a versão nova assim que abre. Com uma versão nova assinada, o
//! ingresso numa sessão fica travado: quem instala é o `argos-update.exe`, como SYSTEM,
//! que depois fecha e reabre este cliente já atualizado. A trava não vale para uma prova
//! já em andamento, que nunca é interrompida.
//!
//! Se a procura falha (sem rede, GitHub fora, arquivo inválido), o ingresso é liberado:
//! uma falha da origem não pode impedir uma prova. Pelo mesmo motivo, a trava cai quando
//! o atualizador avisa, no registro, que terminou sem instalar, e cai sozinha se a
//! atualização não se instala em [`PENDING_LIMIT`] (o atualizador nem rodou).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use argos_common::update::{MAX_MANIFEST_BYTES, MAX_SIGNATURE_BYTES, Version, signature_url};
use tokio::sync::watch;

use crate::settings::UpdateSource;

/// Quanto o ingresso espera a procura terminar antes de liberar.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
/// Tempo de cada pedido ao GitHub ou ao espelho.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Depois disso, uma atualização pendente que não se instalou para de travar o ingresso.
pub const PENDING_LIMIT: Duration = Duration::from_secs(10 * 60);
/// Mensagem da página do código enquanto a atualização é instalada.
pub const PENDING_MESSAGE: &str =
    "O ARGOS está sendo atualizado. Aguarde alguns instantes e tente novamente.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateState {
    /// A procura ainda não terminou.
    Checking,
    /// Não há versão nova, ou não há de onde procurar.
    UpToDate,
    /// Há uma versão nova assinada, ainda não instalada.
    Pending(Version),
    /// A procura falhou; o ingresso fica liberado (P-20).
    Unavailable,
}

/// Estado da procura, compartilhado entre a tarefa que procura e as páginas.
pub struct UpdateGate {
    state: watch::Sender<UpdateState>,
    pending_since: Mutex<Option<Instant>>,
    /// O atualizador terminou a volta deste login sem instalar.
    updater_gave_up: Box<dyn Fn() -> bool + Send + Sync>,
}

impl UpdateGate {
    /// Sem procura: desenvolvimento ou cliente sem chave pública da release.
    pub fn up_to_date() -> Self {
        Self::with(UpdateState::UpToDate)
    }

    /// Procura em andamento.
    pub fn checking() -> Self {
        Self::with(UpdateState::Checking)
    }

    fn with(state: UpdateState) -> Self {
        Self {
            state: watch::Sender::new(state),
            pending_since: Mutex::new(None),
            updater_gave_up: Box::new(|| false),
        }
    }

    /// Como saber se o atualizador desistiu desta volta; consultado a cada ingresso.
    pub fn with_updater(mut self, gave_up: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.updater_gave_up = Box::new(gave_up);
        self
    }

    pub fn current(&self) -> UpdateState {
        *self.state.borrow()
    }

    pub fn set(&self, state: UpdateState) {
        if let Ok(mut since) = self.pending_since.lock() {
            *since = matches!(state, UpdateState::Pending(_)).then(Instant::now);
        }
        self.state.send_replace(state);
    }

    /// Espera a procura terminar, até `limit`. Se não terminar, libera (P-20).
    pub async fn settled(&self, limit: Duration) -> UpdateState {
        let mut receiver = self.state.subscribe();
        match tokio::time::timeout(limit, receiver.wait_for(|s| *s != UpdateState::Checking)).await
        {
            Ok(Ok(state)) => *state,
            _ => UpdateState::Unavailable,
        }
    }

    /// O ingresso fica travado: há versão nova pendente há menos de [`PENDING_LIMIT`] e o
    /// atualizador ainda não desistiu dela.
    pub fn blocks_enrollment(&self, state: UpdateState) -> bool {
        self.blocks_at(state, Instant::now())
    }

    fn blocks_at(&self, state: UpdateState, now: Instant) -> bool {
        let UpdateState::Pending(_) = state else {
            return false;
        };
        if (self.updater_gave_up)() {
            return false;
        }
        self.pending_since
            .lock()
            .ok()
            .and_then(|since| *since)
            .is_none_or(|since| now.saturating_duration_since(since) < PENDING_LIMIT)
    }
}

/// Versão deste executável, a do workspace.
pub fn installed_version() -> Option<Version> {
    env!("CARGO_PKG_VERSION").parse().ok()
}

/// Procura a versão nova: arquivo de versão, assinatura e comparação (P-19).
pub async fn check(source: &UpdateSource, installed: Version) -> UpdateState {
    let Ok(client) = reqwest::Client::builder()
        .https_only(source.https_only)
        .timeout(REQUEST_TIMEOUT)
        .build()
    else {
        return UpdateState::Unavailable;
    };
    let manifest = match fetch(&client, &source.manifest_url, MAX_MANIFEST_BYTES).await {
        Ok(Some(bytes)) => bytes,
        // Nenhuma release com arquivo de versão ainda (L-10).
        Ok(None) => return UpdateState::UpToDate,
        Err(()) => return UpdateState::Unavailable,
    };
    let signature = match fetch(
        &client,
        &signature_url(&source.manifest_url),
        MAX_SIGNATURE_BYTES,
    )
    .await
    {
        Ok(Some(bytes)) => bytes,
        _ => return UpdateState::Unavailable,
    };
    match source.key.verify(&manifest, &signature) {
        Ok(manifest) if manifest.is_newer_than(installed) => UpdateState::Pending(manifest.version),
        Ok(_) => UpdateState::UpToDate,
        Err(_) => UpdateState::Unavailable,
    }
}

/// Corpo até `limit` bytes; `Ok(None)` para `404`.
async fn fetch(client: &reqwest::Client, url: &str, limit: usize) -> Result<Option<Vec<u8>>, ()> {
    let mut response = client.get(url).send().await.map_err(drop)?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(drop)? {
        if body.len() + chunk.len() > limit {
            return Err(());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Some(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_a_recent_pending_update_blocks_enrollment() {
        let gate = UpdateGate::checking();
        assert!(!gate.blocks_enrollment(UpdateState::Checking));
        assert!(!gate.blocks_enrollment(UpdateState::UpToDate));
        assert!(!gate.blocks_enrollment(UpdateState::Unavailable));
        gate.set(UpdateState::Pending(Version::new(0, 2, 0)));
        let state = gate.current();
        assert!(gate.blocks_enrollment(state));
        // Um atualizador com defeito não pode impedir a prova para sempre.
        let later = Instant::now() + PENDING_LIMIT + Duration::from_secs(1);
        assert!(!gate.blocks_at(state, later));
    }

    #[tokio::test]
    async fn the_updater_giving_up_releases_enrollment_at_once() {
        let gave_up = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = std::sync::Arc::clone(&gave_up);
        let gate = UpdateGate::checking()
            .with_updater(move || flag.load(std::sync::atomic::Ordering::SeqCst));
        gate.set(UpdateState::Pending(Version::new(0, 2, 0)));
        assert!(gate.blocks_enrollment(gate.current()));
        // Prova em outra sessão, falha de rede ou de instalação: o aviso vale na hora.
        gave_up.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(!gate.blocks_enrollment(gate.current()));
    }

    #[tokio::test]
    async fn enrollment_waits_for_the_check_but_not_forever() {
        let gate = std::sync::Arc::new(UpdateGate::checking());
        assert_eq!(
            gate.settled(Duration::from_millis(50)).await,
            UpdateState::Unavailable
        );
        let setter = std::sync::Arc::clone(&gate);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            setter.set(UpdateState::UpToDate);
        });
        assert_eq!(
            gate.settled(Duration::from_secs(5)).await,
            UpdateState::UpToDate
        );
        assert_eq!(UpdateGate::up_to_date().current(), UpdateState::UpToDate);
    }

    #[test]
    fn the_version_of_this_build_is_readable() {
        assert!(installed_version().is_some());
    }
}
