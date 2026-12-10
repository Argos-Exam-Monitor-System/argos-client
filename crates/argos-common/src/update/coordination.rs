//! Exclusão entre ingresso/retomada e instalação (SPEC-015, CA-12).
//!
//! Cada cliente reserva uma trava compartilhada antes de pedir ingresso ou retomar.
//! O atualizador reserva a exclusiva antes da última consulta e a mantém durante
//! fechamento, instalação e tentativas. O arquivo não é substituído nas atualizações;
//! fechá-lo, inclusive na queda de um processo, libera a reserva no sistema operacional.

use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;

/// A reserva vive com o handle. Não contém dados nem precisa de escrita no arquivo.
pub struct UpdateLease {
    _file: File,
}

impl UpdateLease {
    pub fn client(path: &Path) -> io::Result<Option<Self>> {
        Self::acquire(path, false)
    }

    pub fn installer(path: &Path) -> io::Result<Option<Self>> {
        Self::acquire(path, true)
    }

    fn acquire(path: &Path, exclusive: bool) -> io::Result<Option<Self>> {
        // Somente o instalador cria o arquivo. Ausência ou falha nunca libera o ingresso.
        let file = File::open(path)?;
        let result = if exclusive {
            file.try_lock()
        } else {
            file.try_lock_shared()
        };
        match result {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clients_share_the_reservation_and_installation_excludes_every_client() {
        let path = std::env::temp_dir().join(format!("argos-update-lock-{}", uuid::Uuid::new_v4()));
        File::create(&path).unwrap();
        let a = UpdateLease::client(&path).unwrap().unwrap();
        let b = UpdateLease::client(&path).unwrap().unwrap();
        assert!(UpdateLease::installer(&path).unwrap().is_none());
        drop(a);
        assert!(UpdateLease::installer(&path).unwrap().is_none());
        drop(b);
        let installer = UpdateLease::installer(&path).unwrap().unwrap();
        assert!(UpdateLease::client(&path).unwrap().is_none());
        assert!(UpdateLease::installer(&path).unwrap().is_none());
        drop(installer);
        assert!(UpdateLease::client(&path).unwrap().is_some());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_reservation_is_enforced_between_separate_processes() {
        const CHILD_PATH: &str = "ARGOS_SYNTHETIC_LOCK_CHILD_PATH";
        const CHILD_MODE: &str = "ARGOS_SYNTHETIC_LOCK_CHILD_MODE";
        if let Some(path) = std::env::var_os(CHILD_PATH) {
            let mode = std::env::var(CHILD_MODE).unwrap();
            assert_eq!(
                UpdateLease::client(Path::new(&path)).unwrap().is_some(),
                mode != "installer"
            );
            assert_eq!(
                UpdateLease::installer(Path::new(&path)).unwrap().is_some(),
                mode == "free"
            );
            return;
        }
        let path =
            std::env::temp_dir().join(format!("argos-process-lock-{}", uuid::Uuid::new_v4()));
        File::create(&path).unwrap();
        for mode in ["client", "installer", "free"] {
            let lease = match mode {
                "client" => UpdateLease::client(&path).unwrap(),
                "installer" => UpdateLease::installer(&path).unwrap(),
                _ => None,
            };
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "update::coordination::tests::the_reservation_is_enforced_between_separate_processes", "--nocapture"])
                .env(CHILD_PATH, &path).env(CHILD_MODE, mode).output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
            drop(lease);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_missing_coordination_file_is_an_error_and_is_never_created_by_a_client() {
        let path =
            std::env::temp_dir().join(format!("argos-missing-lock-{}", uuid::Uuid::new_v4()));
        assert!(UpdateLease::client(&path).is_err());
        assert!(UpdateLease::installer(&path).is_err());
        assert!(!path.exists());
    }
}
