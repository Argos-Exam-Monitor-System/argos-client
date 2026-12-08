//! Modo Janelas sem o Windows: decide quando a troca de foco e a janela oculta
//! da captura viram evento (SPEC-007, P-06 e P-07).

use std::collections::HashSet;

use serde_json::{Map, Value};

use crate::capture::CaptureSchedule;
use crate::{Finding, cut};

/// Corte do título enviado (SPEC-007, P-06).
pub const TITLE_LIMIT: usize = 512;

const WDA_MONITOR: u32 = 0x1;
const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11;

/// Janela em primeiro plano. Em aplicativo empacotado, `pid` e `process_name`
/// são os do aplicativo, não os do `ApplicationFrameHost.exe`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusedWindow {
    pub handle: u64,
    pub pid: u32,
    pub process_name: Option<String>,
    pub title: String,
}

/// Janela com afinidade que a tira da captura de tela.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenWindow {
    pub handle: u64,
    pub pid: u32,
    pub process_name: Option<String>,
    pub path: Option<String>,
    pub signer: Option<String>,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub affinity: u32,
}

fn insert_text(data: &mut Map<String, Value>, field: &str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        data.insert(field.to_owned(), value.into());
    }
}

/// Lembra a última janela em foco registrada.
#[derive(Default)]
pub(crate) struct FocusTracker {
    last: Option<(u64, u32, String)>,
}

impl FocusTracker {
    /// Recebe a janela em foco. A troca de janela sempre vira evento. A mudança de
    /// título na mesma janela só é vista na varredura (`scan`), o que a limita a
    /// um evento por segundo.
    pub(crate) fn observe(&mut self, window: Option<FocusedWindow>, scan: bool) -> Option<Finding> {
        let window = window?;
        let title = cut(&window.title, TITLE_LIMIT);
        let same_window = self
            .last
            .as_ref()
            .is_some_and(|(handle, pid, _)| *handle == window.handle && *pid == window.pid);
        let same_title = self.last.as_ref().is_some_and(|last| last.2 == title);
        if same_window && (same_title || !scan) {
            return None;
        }
        let mut data = Map::new();
        insert_text(&mut data, "window_title", Some(&title));
        data.insert("pid".to_owned(), window.pid.into());
        insert_text(&mut data, "process_name", window.process_name.as_deref());
        self.last = Some((window.handle, window.pid, title));
        Some(Finding {
            event_type: "window_focus_changed",
            data,
            capture: false,
        })
    }
}

/// Lembra as janelas ocultas já avisadas e a última captura de cada uma.
#[derive(Default)]
pub(crate) struct HiddenTracker {
    schedule: CaptureSchedule<(u64, u32)>,
}

impl HiddenTracker {
    /// Recebe as janelas ocultas da varredura. Cada uma gera alerta com captura ao
    /// ser encontrada e a cada intervalo enquanto continuar oculta.
    pub(crate) fn update(&mut self, windows: Vec<HiddenWindow>, now_ms: u64) -> Vec<Finding> {
        let mut findings = Vec::new();
        let mut present = HashSet::new();
        for window in windows {
            let key = (window.handle, window.pid);
            if !present.insert(key) {
                continue;
            }
            let known = self.schedule.contains(&key);
            // A janela nova marca o instante: o intervalo conta dali.
            if self.schedule.take(key, now_ms) {
                findings.push(finding(&window, known));
            }
        }
        // A janela que deixou de estar oculta sai: se voltar, é outra ocorrência.
        self.schedule.retain(|key| present.contains(key));
        findings
    }
}

fn finding(window: &HiddenWindow, still_active: bool) -> Finding {
    let mut data = Map::new();
    data.insert("pid".to_owned(), window.pid.into());
    insert_text(&mut data, "process_name", window.process_name.as_deref());
    insert_text(&mut data, "path", window.path.as_deref());
    insert_text(&mut data, "signer", window.signer.as_deref());
    insert_text(
        &mut data,
        "window_title",
        Some(&cut(&window.title, TITLE_LIMIT)),
    );
    for (field, value) in [
        ("x", window.x),
        ("y", window.y),
        ("width", window.width),
        ("height", window.height),
    ] {
        data.insert(field.to_owned(), value.into());
    }
    let affinity = match window.affinity {
        WDA_EXCLUDEFROMCAPTURE => "exclude_from_capture".to_owned(),
        WDA_MONITOR => "monitor".to_owned(),
        other => format!("0x{other:x}"),
    };
    data.insert("affinity".to_owned(), affinity.into());
    if still_active {
        data.insert("still_active".to_owned(), Value::Bool(true));
    }
    Finding {
        event_type: "window_hidden_from_capture",
        data,
        capture: true,
    }
}
