//! Log do atualizador, em `C:\ProgramData\Argos\Atualizacoes\argos-update.log`.
//!
//! Uma linha por volta, com a hora em UTC e o resultado: só versões, códigos e motivos,
//! nunca usuário, endereço ou conteúdo recebido (SPEC-015, 7.5). A pasta só é aberta pelo
//! SYSTEM e pelos administradores.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Acima disso, o log atual vira `.old` e começa um novo.
const MAX_BYTES: u64 = 256 * 1024;

pub struct Log {
    path: PathBuf,
}

impl Log {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join("argos-update.log"),
        }
    }

    /// Acrescenta uma linha. Falhar em gravar não muda a volta.
    pub fn write(&self, line: &str) {
        if std::fs::metadata(&self.path).is_ok_and(|meta| meta.len() > MAX_BYTES) {
            let _ = std::fs::rename(&self.path, self.path.with_extension("log.old"));
        }
        let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        else {
            return;
        };
        let now = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
            .format("%Y-%m-%dT%H:%M:%SZ");
        let _ = writeln!(file, "{now} {}", line.replace(['\r', '\n'], " "));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_round_is_one_line_and_a_big_log_is_rotated() {
        let dir = std::env::temp_dir().join(format!("argos-update-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = Log::new(&dir);
        log.write("versão 0.1.0 em dia");
        log.write("linha\ncom quebra");
        let text = std::fs::read_to_string(dir.join("argos-update.log")).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with("Z versão 0.1.0 em dia"));
        assert!(lines[1].ends_with("linha com quebra"));

        std::fs::write(
            dir.join("argos-update.log"),
            vec![b'x'; usize::try_from(MAX_BYTES).unwrap() + 1],
        )
        .unwrap();
        log.write("depois da troca");
        assert!(dir.join("argos-update.log.old").exists());
        let text = std::fs::read_to_string(dir.join("argos-update.log")).unwrap();
        assert_eq!(text.lines().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
