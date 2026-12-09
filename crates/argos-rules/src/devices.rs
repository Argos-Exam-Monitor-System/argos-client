//! Modo Dispositivos sem o Windows: monitor adicional e armazenamento removível
//! (SPEC-009, 7.5).

use std::collections::HashSet;

use serde_json::{Map, Value};

use crate::Finding;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    /// Pendrive ou cartão.
    Removable,
    /// Disco fixo ligado por fora.
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveBus {
    Usb,
    Sd,
    Other,
}

/// Unidade de armazenamento ligada por fora. Rótulo, número de série, tamanho e
/// conteúdo não são lidos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// Letra da unidade, sem os dois-pontos.
    pub letter: char,
    pub kind: DriveKind,
    pub bus: DriveBus,
}

/// O que a varredura leu dos dispositivos. `None` é leitura que o sistema não
/// entregou: o estado fica como estava.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Devices {
    /// Saídas de vídeo ativas.
    pub monitors: Option<u32>,
    /// Unidades removíveis e externas conectadas.
    pub drives: Option<Vec<Drive>>,
}

/// Guarda a quantidade de monitores e as unidades da leitura anterior.
#[derive(Default)]
pub(crate) struct DeviceTracker {
    monitors: Option<u32>,
    /// `None` antes da primeira leitura das unidades.
    drives: Option<HashSet<char>>,
}

impl DeviceTracker {
    pub(crate) fn update(&mut self, reading: Devices) -> Vec<Finding> {
        let mut findings = Vec::new();
        if let Some(monitors) = reading.monitors {
            // Um monitor só nunca é "adicional": a tela que volta de 0 para 1 não avisa.
            let grew = self.monitors.is_none_or(|previous| monitors > previous);
            if monitors > 1 && grew {
                let mut data = Map::new();
                data.insert("monitors".to_owned(), monitors.into());
                match self.monitors {
                    Some(previous) => data.insert("previous".to_owned(), previous.into()),
                    // Sem leitura anterior, o monitor já estava ligado na partida (P-01).
                    None => data.insert("already_connected".to_owned(), Value::Bool(true)),
                };
                findings.push(Finding {
                    event_type: "monitor_connected",
                    data,
                    capture: true,
                });
            }
            self.monitors = Some(monitors);
        }
        if let Some(drives) = reading.drives {
            let baseline = self.drives.is_none();
            let known = self.drives.take().unwrap_or_default();
            let mut present = HashSet::new();
            for drive in drives {
                if !present.insert(drive.letter) || known.contains(&drive.letter) {
                    continue;
                }
                findings.push(connected(&drive, baseline));
            }
            // A unidade retirada sai: se voltar, é outra conexão.
            self.drives = Some(present);
        }
        findings
    }
}

/// Registro, não alerta: sem pedido de captura.
fn connected(drive: &Drive, already_connected: bool) -> Finding {
    let mut data = Map::new();
    data.insert("drive".to_owned(), format!("{}:", drive.letter).into());
    let kind = match drive.kind {
        DriveKind::Removable => "removable",
        DriveKind::External => "external",
    };
    data.insert("kind".to_owned(), kind.into());
    let bus = match drive.bus {
        DriveBus::Usb => "usb",
        DriveBus::Sd => "sd",
        DriveBus::Other => "other",
    };
    data.insert("bus".to_owned(), bus.into());
    if already_connected {
        data.insert("already_connected".to_owned(), Value::Bool(true));
    }
    Finding {
        event_type: "removable_storage_connected",
        data,
        capture: false,
    }
}
