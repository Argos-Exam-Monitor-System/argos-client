//! Uma volta do atualizador, no login de um usuário (SPEC-015, D-04, P-19, P-20 e P-22).
//!
//! 1. Lê a versão instalada, gravada pelo MSI no registro.
//! 2. Procura o arquivo de versão e confere a assinatura.
//! 3. Sem prova em andamento em nenhuma sessão, baixa o MSI e confere tamanho e SHA-256.
//! 4. Confere de novo a prova, fecha os clientes, instala e reabre os clientes.
//!
//! No começo da volta, o aviso para o cliente (`UpdateNotInstalled`) é apagado; no fim,
//! se havia versão nova e ela não foi instalada, é gravado de novo, e o cliente para de
//! esperar por ela (P-20).

use std::fmt;
use std::future::Future;
use std::path::Path;
use std::time::Duration;

use argos_common::update::{Manifest, Version};

use crate::fetch::{FetchError, Fetcher};

/// Outra instalação do Windows Installer em andamento: tenta de novo daqui a pouco.
pub const INSTALL_BUSY: u32 = 1618;
/// Instalada; um arquivo em uso, o próprio atualizador, é trocado no próximo reinício.
pub const INSTALL_REBOOT: u32 = 3010;
/// Valor do aviso quando nem foi possível saber a versão nova.
pub const UNKNOWN_VERSION: &str = "*";

/// De onde vêm o arquivo de versão e o MSI.
pub trait Updates {
    fn manifest(&self) -> impl Future<Output = Result<Option<Manifest>, FetchError>>;
    fn msi(&self, manifest: &Manifest, path: &Path)
    -> impl Future<Output = Result<(), FetchError>>;
}

impl Updates for Fetcher {
    async fn manifest(&self) -> Result<Option<Manifest>, FetchError> {
        Fetcher::manifest(self).await
    }

    async fn msi(&self, manifest: &Manifest, path: &Path) -> Result<(), FetchError> {
        Fetcher::msi(self, manifest, path).await
    }
}

/// O que a volta faz na máquina; nos testes, um registro do que foi pedido.
pub trait Host {
    /// Reserva exclusiva da instalação, incompatível com ingresso e retomada.
    type InstallationGuard;
    fn try_begin_installation(&self) -> Option<Self::InstallationGuard>;
    /// Versão gravada no registro pelo MSI; `None` sem instalação.
    fn installed_version(&self) -> Option<Version>;
    /// Alguma sessão do Windows tem prova em andamento (sinal `ArgosMonitoring`).
    fn exam_in_progress(&self) -> bool;
    /// Fecha o `argos-client.exe` instalado em todas as sessões.
    fn close_clients(&mut self);
    /// Roda o `msiexec` e devolve o código de saída; `None` se nem começou.
    fn install(&mut self, msi: &Path) -> Option<u32>;
    /// Abre o cliente em cada sessão com usuário em que ele não está aberto.
    fn open_clients(&mut self);
    /// Grava o aviso de que a volta terminou sem instalar, ou o apaga com `None`.
    fn set_not_installed(&mut self, version: Option<&str>);
}

/// Novas tentativas quando outra instalação está em andamento.
#[derive(Debug, Clone, Copy)]
pub struct Retry {
    pub attempts: u32,
    pub delay: Duration,
}

pub const RETRY: Retry = Retry {
    attempts: 3,
    delay: Duration::from_secs(20),
};

/// Como a volta terminou. Vai para o log: só versões, códigos e motivos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Sem `Version` no registro: o MSI não está instalado.
    NotInstalled,
    /// Ainda não há release com arquivo de versão.
    NoRelease,
    UpToDate(Version),
    CheckFailed(FetchError),
    /// Prova, ingresso/retomada reservados ou trava indisponível: próximo login.
    Deferred(Version),
    DownloadFailed(Version, FetchError),
    Installed {
        from: Version,
        to: Version,
        reboot: bool,
    },
    InstallFailed {
        version: Version,
        code: Option<u32>,
    },
}

impl Outcome {
    /// Valor do aviso para o cliente: `Some` quando havia (ou podia haver) versão nova e
    /// ela não foi instalada nesta volta.
    pub fn not_installed(&self) -> Option<String> {
        match self {
            Self::NotInstalled | Self::NoRelease | Self::UpToDate(_) | Self::Installed { .. } => {
                None
            }
            Self::CheckFailed(_) => Some(UNKNOWN_VERSION.to_string()),
            Self::Deferred(version)
            | Self::DownloadFailed(version, _)
            | Self::InstallFailed { version, .. } => Some(version.to_string()),
        }
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled => write!(f, "sem versão instalada no registro"),
            Self::NoRelease => write!(f, "nenhuma release com arquivo de versão"),
            Self::UpToDate(version) => write!(f, "versão {version} em dia"),
            Self::CheckFailed(error) => write!(f, "procura falhou: {error}"),
            Self::Deferred(version) => write!(
                f,
                "versão {version} adiada: prova ou reserva de instalação indisponível"
            ),
            Self::DownloadFailed(version, error) => {
                write!(f, "download da versão {version} falhou: {error}")
            }
            Self::Installed { from, to, reboot } => {
                write!(f, "versão {to} instalada (antes {from})")?;
                if *reboot {
                    write!(f, "; o atualizador é trocado no próximo reinício")?;
                }
                Ok(())
            }
            Self::InstallFailed {
                version,
                code: Some(code),
            } => write!(f, "instalação da versão {version} falhou: código {code}"),
            Self::InstallFailed {
                version,
                code: None,
            } => write!(
                f,
                "instalação da versão {version} falhou: msiexec não abriu"
            ),
        }
    }
}

/// Faz uma volta completa, com o aviso para o cliente.
pub async fn update(
    updates: &impl Updates,
    host: &mut impl Host,
    dir: &Path,
    retry: Retry,
) -> Outcome {
    host.set_not_installed(None);
    let outcome = attempt(updates, host, dir, retry).await;
    if let Some(version) = outcome.not_installed() {
        host.set_not_installed(Some(&version));
    }
    outcome
}

async fn attempt(
    updates: &impl Updates,
    host: &mut impl Host,
    dir: &Path,
    retry: Retry,
) -> Outcome {
    let Some(installed) = host.installed_version() else {
        return Outcome::NotInstalled;
    };
    let manifest = match updates.manifest().await {
        Ok(Some(manifest)) => manifest,
        Ok(None) => return Outcome::NoRelease,
        Err(error) => return Outcome::CheckFailed(error),
    };
    // Igual ou menor nunca é atualização (P-19).
    if !manifest.is_newer_than(installed) {
        return Outcome::UpToDate(installed);
    }
    let version = manifest.version;
    if host.exam_in_progress() {
        return Outcome::Deferred(version);
    }
    clear_downloads(dir);
    let part = dir.join(format!("argos-client-{version}.msi.part"));
    if let Err(error) = updates.msi(&manifest, &part).await {
        return Outcome::DownloadFailed(version, error);
    }
    let msi = dir.join(format!("argos-client-{version}.msi"));
    if std::fs::rename(&part, &msi).is_err() {
        let _ = std::fs::remove_file(&part);
        return Outcome::DownloadFailed(version, FetchError::Disk);
    }
    // A reserva é adquirida antes da última consulta e mantida até o fim da
    // instalação. Nenhum cliente pode iniciar ingresso/retomada nesse intervalo.
    let Some(installation) = host.try_begin_installation() else {
        let _ = std::fs::remove_file(&msi);
        return Outcome::Deferred(version);
    };
    // Conserva o sinal anterior também para clientes de versões antigas.
    if host.exam_in_progress() {
        let _ = std::fs::remove_file(&msi);
        return Outcome::Deferred(version);
    }
    host.close_clients();
    let mut code = None;
    for attempt in 0..retry.attempts.max(1) {
        if attempt > 0 {
            tokio::time::sleep(retry.delay).await;
        }
        code = host.install(&msi);
        if code != Some(INSTALL_BUSY) {
            break;
        }
    }
    // O MSI grava a versão no registro: é ela que diz se a instalação valeu.
    let after = host.installed_version();
    // Outro login pode ter aberto um cliente enquanto a instalação corria. Ele
    // ainda não pode ingressar, pois a reserva segue exclusiva. Fechá-lo garante
    // que a reabertura use o executável recém-instalado, sem perder a partida
    // entre a saída de um cliente bloqueado e a enumeração de `open_clients`.
    host.close_clients();
    drop(installation);
    host.open_clients();
    let _ = std::fs::remove_file(&msi);
    match code {
        Some(0 | INSTALL_REBOOT) if after == Some(version) => Outcome::Installed {
            from: installed,
            to: version,
            reboot: code == Some(INSTALL_REBOOT),
        },
        _ => Outcome::InstallFailed { version, code },
    }
}

/// Apaga MSIs de voltas anteriores. O log fica.
fn clear_downloads(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".msi") || name.ends_with(".msi.part") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use argos_common::update::UpdateKey;

    use super::*;
    use crate::fetch::tests::{keys, signed_manifest};

    /// Origem falsa: devolve o arquivo de versão e grava o MSI como o download faria.
    struct FakeUpdates {
        manifest: Result<Option<Manifest>, FetchError>,
        download: Result<(), FetchError>,
    }

    impl Updates for FakeUpdates {
        async fn manifest(&self) -> Result<Option<Manifest>, FetchError> {
            self.manifest.clone()
        }

        async fn msi(&self, _: &Manifest, path: &Path) -> Result<(), FetchError> {
            if self.download.is_ok() {
                std::fs::write(path, b"msi").unwrap();
            }
            self.download
        }
    }

    /// Máquina falsa: registra o que a volta pediu, na ordem.
    #[derive(Default)]
    struct FakeHost {
        coordination: Option<PathBuf>,
        before_close: Option<Box<dyn FnOnce()>>,
        installed: Option<Version>,
        /// Respostas sucessivas de "há prova em andamento?".
        exams: std::cell::RefCell<Vec<bool>>,
        codes: Vec<u32>,
        /// Versão que o MSI grava no registro quando sai com 0 ou 3010.
        writes: Option<Version>,
        calls: Vec<String>,
        notice: Option<String>,
    }

    impl Host for FakeHost {
        type InstallationGuard = Option<argos_common::update::coordination::UpdateLease>;
        fn try_begin_installation(&self) -> Option<Self::InstallationGuard> {
            match &self.coordination {
                Some(path) => argos_common::update::coordination::UpdateLease::installer(path)
                    .ok()
                    .flatten()
                    .map(Some),
                None => Some(None),
            }
        }
        fn installed_version(&self) -> Option<Version> {
            self.installed
        }
        fn exam_in_progress(&self) -> bool {
            let mut exams = self.exams.borrow_mut();
            if exams.is_empty() {
                false
            } else {
                exams.remove(0)
            }
        }
        fn close_clients(&mut self) {
            if let Some(before_close) = self.before_close.take() {
                before_close();
            }
            self.calls.push("fechar".into());
        }
        fn install(&mut self, msi: &Path) -> Option<u32> {
            if let Some(path) = &self.coordination {
                assert!(
                    argos_common::update::coordination::UpdateLease::client(path)
                        .unwrap()
                        .is_none(),
                    "a reserva continua exclusiva durante toda tentativa de instalação"
                );
            }
            assert!(msi.exists(), "o MSI conferido está no lugar");
            let code = if self.codes.is_empty() {
                0
            } else {
                self.codes.remove(0)
            };
            self.calls.push(format!("instalar {code}"));
            if code == 0 || code == INSTALL_REBOOT {
                self.installed = self.writes;
            }
            Some(code)
        }
        fn open_clients(&mut self) {
            if let Some(path) = &self.coordination {
                assert!(
                    argos_common::update::coordination::UpdateLease::client(path)
                        .unwrap()
                        .is_some(),
                    "o cliente reaberto já pode reservar sua próxima prova"
                );
            }
            self.calls.push("abrir".into());
        }
        fn set_not_installed(&mut self, version: Option<&str>) {
            self.notice = version.map(str::to_string);
        }
    }

    const NOW: Retry = Retry {
        attempts: 3,
        delay: Duration::ZERO,
    };

    fn manifest(version: &str) -> Manifest {
        let (signing, key): (_, UpdateKey) = keys();
        let (manifest, signature) = signed_manifest(&signing, version, b"msi");
        key.verify(&manifest, &signature).unwrap()
    }

    fn found(version: &str) -> FakeUpdates {
        FakeUpdates {
            manifest: Ok(Some(manifest(version))),
            download: Ok(()),
        }
    }

    fn host(installed: Version) -> FakeHost {
        FakeHost {
            installed: Some(installed),
            writes: Some(Version::new(0, 2, 0)),
            // Um aviso antigo, de uma volta anterior.
            notice: Some("0.1.5".into()),
            ..FakeHost::default()
        }
    }

    fn dir(test: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("argos-update-flow-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn a_newer_signed_version_is_installed_and_the_clients_come_back() {
        let dir = dir("instala");
        std::fs::write(dir.join("argos-client-0.1.9.msi"), b"velho").unwrap();
        std::fs::write(dir.join("argos-update.log"), b"log").unwrap();
        let mut host = host(Version::new(0, 1, 0));
        host.codes = vec![INSTALL_REBOOT];
        let outcome = update(&found("0.2.0"), &mut host, &dir, NOW).await;
        assert_eq!(
            outcome,
            Outcome::Installed {
                from: Version::new(0, 1, 0),
                to: Version::new(0, 2, 0),
                reboot: true
            }
        );
        assert_eq!(host.calls, ["fechar", "instalar 3010", "fechar", "abrir"]);
        assert_eq!(host.notice, None);
        // Sobra só o log: nem o MSI velho nem o novo ficam na pasta.
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, ["argos-update.log"]);
        assert!(
            outcome
                .to_string()
                .contains("0.2.0 instalada (antes 0.1.0)")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_same_or_an_older_version_is_never_installed() {
        let dir = dir("igual");
        for version in ["0.2.0", "0.1.9"] {
            let mut host = host(Version::new(0, 2, 0));
            let outcome = update(&found(version), &mut host, &dir, NOW).await;
            assert_eq!(outcome, Outcome::UpToDate(Version::new(0, 2, 0)));
            assert!(host.calls.is_empty());
            assert_eq!(host.notice, None);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_exam_in_progress_defers_before_and_after_the_download() {
        let dir = dir("prova");
        let mut host = host(Version::new(0, 1, 0));
        host.exams = vec![true].into();
        let outcome = update(&found("0.2.0"), &mut host, &dir, NOW).await;
        assert_eq!(outcome, Outcome::Deferred(Version::new(0, 2, 0)));
        assert!(host.calls.is_empty());
        // O cliente para de esperar: a versão nova fica para o próximo login.
        assert_eq!(host.notice.as_deref(), Some("0.2.0"));

        // A prova começou durante o download.
        let mut host = host_after_download();
        let outcome = update(&found("0.2.0"), &mut host, &dir, NOW).await;
        assert_eq!(outcome, Outcome::Deferred(Version::new(0, 2, 0)));
        assert!(host.calls.is_empty());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn host_after_download() -> FakeHost {
        let host = host(Version::new(0, 1, 0));
        *host.exams.borrow_mut() = vec![false, true];
        host
    }

    #[tokio::test]
    async fn failures_leave_the_installed_version_and_release_the_client() {
        let dir = dir("falhas");
        let mut host = host(Version::new(0, 1, 0));
        let offline = FakeUpdates {
            manifest: Err(FetchError::Network),
            download: Ok(()),
        };
        let outcome = update(&offline, &mut host, &dir, NOW).await;
        assert_eq!(outcome, Outcome::CheckFailed(FetchError::Network));
        assert_eq!(host.notice.as_deref(), Some(UNKNOWN_VERSION));

        let mut host = host_with_codes(vec![]);
        let corrupt = FakeUpdates {
            manifest: Ok(Some(manifest("0.2.0"))),
            download: Err(FetchError::Mismatch),
        };
        let outcome = update(&corrupt, &mut host, &dir, NOW).await;
        assert_eq!(
            outcome,
            Outcome::DownloadFailed(Version::new(0, 2, 0), FetchError::Mismatch)
        );
        assert!(host.calls.is_empty());
        assert_eq!(host.notice.as_deref(), Some("0.2.0"));

        // O Windows Installer volta atrás: o cliente antigo é reaberto.
        let mut host = host_with_codes(vec![1603]);
        let outcome = update(&found("0.2.0"), &mut host, &dir, NOW).await;
        assert_eq!(
            outcome,
            Outcome::InstallFailed {
                version: Version::new(0, 2, 0),
                code: Some(1603)
            }
        );
        assert_eq!(host.calls, ["fechar", "instalar 1603", "fechar", "abrir"]);
        assert_eq!(host.notice.as_deref(), Some("0.2.0"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn host_with_codes(codes: Vec<u32>) -> FakeHost {
        let mut host = host(Version::new(0, 1, 0));
        host.codes = codes;
        host
    }

    #[tokio::test]
    async fn another_installation_in_progress_is_retried() {
        let dir = dir("ocupado");
        let mut host = host_with_codes(vec![INSTALL_BUSY, 0]);
        let outcome = update(&found("0.2.0"), &mut host, &dir, NOW).await;
        assert!(matches!(outcome, Outcome::Installed { reboot: false, .. }));
        assert_eq!(
            host.calls,
            ["fechar", "instalar 1618", "instalar 0", "fechar", "abrir"]
        );

        let mut host = host_with_codes(vec![INSTALL_BUSY; 3]);
        let outcome = update(&found("0.2.0"), &mut host, &dir, NOW).await;
        assert_eq!(
            outcome,
            Outcome::InstallFailed {
                version: Version::new(0, 2, 0),
                code: Some(INSTALL_BUSY)
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_client_reserving_during_download_prevents_closing_and_installation() {
        use argos_common::update::coordination::UpdateLease;
        use std::sync::{Arc, Barrier};

        struct DuringDownload {
            start: Arc<Barrier>,
            ready: Arc<Barrier>,
        }
        impl Updates for DuringDownload {
            async fn manifest(&self) -> Result<Option<Manifest>, FetchError> {
                Ok(Some(manifest("0.2.0")))
            }
            async fn msi(&self, _: &Manifest, path: &Path) -> Result<(), FetchError> {
                std::fs::write(path, b"msi").unwrap();
                self.start.wait();
                self.ready.wait();
                Ok(())
            }
        }

        let dir = dir("client-wins");
        let path = dir.join("update.lock");
        std::fs::File::create(&path).unwrap();
        let start = Arc::new(Barrier::new(2));
        let ready = Arc::new(Barrier::new(2));
        let (release, released) = std::sync::mpsc::channel::<()>();
        let worker = {
            let (path, start, ready) = (path.clone(), Arc::clone(&start), Arc::clone(&ready));
            std::thread::spawn(move || {
                start.wait();
                let _proof = UpdateLease::client(&path).unwrap().unwrap();
                ready.wait();
                let _ = released.recv();
            })
        };
        let mut host = host(Version::new(0, 1, 0));
        host.coordination = Some(path.clone());
        // Nenhuma varredura publicou o sinal antigo: quem garante é a reserva real.
        let outcome = update(&DuringDownload { start, ready }, &mut host, &dir, NOW).await;
        assert_eq!(outcome, Outcome::Deferred(Version::new(0, 2, 0)));
        assert!(host.calls.is_empty());
        assert_eq!(host.notice.as_deref(), Some("0.2.0"));
        drop(release);
        worker.join().unwrap();
        assert!(UpdateLease::installer(&path).unwrap().is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn installation_excludes_a_client_starting_between_the_last_check_and_close() {
        use argos_common::update::coordination::UpdateLease;

        let dir = dir("installer-wins");
        let path = dir.join("update.lock");
        std::fs::File::create(&path).unwrap();
        for codes in [vec![INSTALL_BUSY, 0], vec![1603]] {
            let mut host = host(Version::new(0, 1, 0));
            host.coordination = Some(path.clone());
            host.codes = codes;
            let other_session = path.clone();
            host.before_close = Some(Box::new(move || {
                // O mesmo ponto da sonda que reproduziu a falha, numa outra thread.
                assert!(
                    std::thread::spawn(move || {
                        UpdateLease::client(&other_session).unwrap().is_none()
                    })
                    .join()
                    .unwrap()
                );
            }));
            let outcome = update(&found("0.2.0"), &mut host, &dir, NOW).await;
            assert!(matches!(
                outcome,
                Outcome::Installed { .. } | Outcome::InstallFailed { .. }
            ));
            assert_eq!(host.calls.first().map(String::as_str), Some("fechar"));
            assert_eq!(host.calls.last().map(String::as_str), Some("abrir"));
            // Sucesso, falha e 1618 não deixam a trava presa depois da volta.
            assert!(UpdateLease::client(&path).unwrap().is_some());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_missing_coordination_file_defers_without_closing_any_client() {
        let dir = dir("missing-coordination");
        let mut host = host(Version::new(0, 1, 0));
        host.coordination = Some(dir.join("missing.lock"));
        let outcome = update(&found("0.2.0"), &mut host, &dir, NOW).await;
        assert_eq!(outcome, Outcome::Deferred(Version::new(0, 2, 0)));
        assert!(host.calls.is_empty());
        assert!(!dir.join("missing.lock").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn without_an_installation_or_a_release_nothing_happens() {
        let dir = dir("nada");
        let mut empty = FakeHost::default();
        let outcome = update(&found("0.2.0"), &mut empty, &dir, NOW).await;
        assert_eq!(outcome, Outcome::NotInstalled);

        let mut host = host(Version::new(0, 1, 0));
        let none = FakeUpdates {
            manifest: Ok(None),
            download: Ok(()),
        };
        assert_eq!(
            update(&none, &mut host, &dir, NOW).await,
            Outcome::NoRelease
        );
        assert!(host.calls.is_empty());
        assert_eq!(host.notice, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_log_line_has_only_versions_codes_and_reasons() {
        let lines = [
            Outcome::CheckFailed(FetchError::Status(503)).to_string(),
            Outcome::Deferred(Version::new(0, 2, 0)).to_string(),
            Outcome::InstallFailed {
                version: Version::new(0, 2, 0),
                code: None,
            }
            .to_string(),
        ];
        assert_eq!(lines[0], "procura falhou: a origem respondeu 503");
        assert_eq!(
            lines[1],
            "versão 0.2.0 adiada: prova ou reserva de instalação indisponível"
        );
        assert_eq!(
            lines[2],
            "instalação da versão 0.2.0 falhou: msiexec não abriu"
        );
    }
}
