//! Junta os modos de coleta: recebe o que os coletores leram e devolve os achados
//! na ordem em que viram evento. Não lê relógio nem sistema.

use std::collections::{HashMap, HashSet};

use argos_common::VerifiedBlacklist;

use crate::Finding;
use crate::browser::{BrowserTracker, BrowserWindow, Capture};
use crate::capture::{CaptureSchedule, Screen, in_focus};
use crate::devices::{DeviceTracker, Devices};
use crate::extensions::{Extension, ExtensionTracker};
use crate::integrity::{Integrity, IntegrityTracker};
use crate::processes::{ProcessDetails, ProcessEntry, ProcessKey, ProcessTracker};
use crate::windows::{FocusTracker, FocusedWindow, HiddenTracker, HiddenWindow};

/// O que a varredura leu das janelas.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Desktop {
    pub focused: Option<FocusedWindow>,
    pub hidden: Vec<HiddenWindow>,
    /// Processos que têm alguma janela visível.
    pub window_pids: HashSet<u32>,
    pub shell_pid: Option<u32>,
}

/// Tudo o que uma varredura leu. As leituras da SPEC-009 que não foram feitas nesta
/// volta ficam `None`, e o modo correspondente continua como estava: o navegador
/// pode não responder a tempo e as extensões são relidas em intervalo maior.
#[derive(Default)]
pub struct Readings {
    pub processes: Vec<ProcessEntry>,
    /// Dados dos processos que `Modes::unknown` apontou.
    pub details: HashMap<ProcessKey, ProcessDetails>,
    pub desktop: Desktop,
    /// Janelas do Chrome e do Edge.
    pub browsers: Option<Vec<BrowserWindow>>,
    pub integrity: Option<Integrity>,
    /// Extensões habilitadas no navegador e instaladas no VS Code.
    pub extensions: Option<Vec<Extension>>,
    pub devices: Option<Devices>,
}

/// Estado dos modos durante um período de monitoramento. Ao parar, descarte;
/// ao recomeçar, crie outro: a primeira leitura de cada modo volta a ser a de partida.
#[derive(Default)]
pub struct Modes {
    processes: ProcessTracker,
    focus: FocusTracker,
    hidden: HiddenTracker,
    browser: BrowserTracker,
    integrity: IntegrityTracker,
    extensions: ExtensionTracker,
    devices: DeviceTracker,
    /// Última captura de cada item da blacklist com programa ou página aberta.
    schedule: CaptureSchedule<String>,
    screen: Screen,
    /// Versão da blacklist da última varredura; `None` antes da primeira.
    version: Option<i32>,
}

impl Modes {
    pub fn new() -> Self {
        Self::default()
    }

    /// Processos da varredura cujos detalhes ainda precisam ser lidos.
    pub fn unknown(&self, scan: &[ProcessEntry]) -> Vec<ProcessEntry> {
        self.processes.unknown(scan)
    }

    /// Varredura de 1 segundo: processos, janelas, navegador, integridade,
    /// extensões, dispositivos e, por fim, as capturas que venceram.
    pub fn scan(
        &mut self,
        readings: Readings,
        blacklist: Option<&VerifiedBlacklist>,
        now_ms: u64,
    ) -> Vec<Finding> {
        let version = blacklist.map_or(0, VerifiedBlacklist::version);
        let baseline = self.version.is_none();
        let reclassify = !baseline && self.version != Some(version);
        self.version = Some(version);
        let desktop = readings.desktop;
        let mut findings = Vec::new();
        if reclassify {
            findings.extend(self.processes.reclassify(blacklist));
        }
        findings.extend(self.processes.update(
            &readings.processes,
            readings.details,
            blacklist,
            baseline,
        ));
        findings.extend(self.hidden.update(desktop.hidden, now_ms));
        self.screen.window_pids = desktop.window_pids;
        self.screen.shell_pid = desktop.shell_pid;
        self.look(desktop.focused.as_ref());
        findings.extend(self.focus.observe(desktop.focused, true));
        let mut capture = Capture {
            focused: self.screen.focused_handle,
            schedule: &mut self.schedule,
            now_ms,
        };
        if reclassify {
            findings.extend(self.browser.reclassify(blacklist, &mut capture));
        }
        if let Some(windows) = readings.browsers {
            findings.extend(self.browser.update(windows, blacklist, &mut capture));
        }
        if let Some(integrity) = readings.integrity {
            findings.extend(self.integrity.update(integrity, now_ms));
        }
        if reclassify {
            findings.extend(self.extensions.reclassify(blacklist));
        }
        if let Some(extensions) = readings.extensions {
            findings.extend(self.extensions.update(extensions, blacklist));
        }
        if let Some(devices) = readings.devices {
            findings.extend(self.devices.update(devices));
        }
        findings.extend(self.captures(now_ms));
        findings
    }

    /// Aviso do Windows de que a janela em primeiro plano mudou.
    pub fn focus_changed(&mut self, window: Option<FocusedWindow>, now_ms: u64) -> Vec<Finding> {
        self.look(window.as_ref());
        let mut findings: Vec<Finding> = self.focus.observe(window, false).into_iter().collect();
        findings.extend(self.captures(now_ms));
        findings
    }

    fn look(&mut self, window: Option<&FocusedWindow>) {
        self.screen.focused_handle = window.map(|window| window.handle);
        self.screen.focused_pid = window.map(|window| window.pid);
        self.screen.focused_name = window.and_then(|window| window.process_name.clone());
    }

    /// Um evento de captura por item cuja janela está em foco, respeitando o intervalo.
    fn captures(&mut self, now_ms: u64) -> Vec<Finding> {
        let occurrences = self.processes.occurrences();
        let pages = self.browser.alerts();
        // O item sem programa nem página aberta sai: a próxima abertura recomeça a contagem.
        self.schedule.retain(|item| {
            occurrences
                .iter()
                .any(|occurrence| occurrence.item == *item)
                || pages.iter().any(|(_, open)| open == item)
        });
        let mut findings = Vec::new();
        for occurrence in &occurrences {
            if in_focus(occurrence, &self.screen)
                && self.schedule.take(occurrence.item.clone(), now_ms)
                && let Some(finding) = self.processes.still_active(occurrence.root)
            {
                findings.push(finding);
            }
        }
        for (window, item) in pages {
            if self.screen.focused_handle == Some(window.0)
                && self.schedule.take(item, now_ms)
                && let Some(finding) = self.browser.still_active(window)
            {
                findings.push(finding);
            }
        }
        findings
    }
}
