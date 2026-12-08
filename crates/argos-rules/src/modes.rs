//! Junta os modos Processos e Janelas: recebe o que os coletores leram e devolve
//! os achados na ordem em que viram evento. Não lê relógio nem sistema.

use std::collections::{HashMap, HashSet};

use argos_common::VerifiedBlacklist;

use crate::Finding;
use crate::capture::{CaptureSchedule, Screen, in_focus};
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

/// Estado dos modos durante um período de monitoramento. Ao parar, descarte;
/// ao recomeçar, crie outro: a primeira varredura volta a ser a de partida.
#[derive(Default)]
pub struct Modes {
    processes: ProcessTracker,
    focus: FocusTracker,
    hidden: HiddenTracker,
    /// Última captura de cada item da blacklist com programa aberto.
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

    /// Varredura de 1 segundo: processos, janelas ocultas, título em foco e captura.
    pub fn scan(
        &mut self,
        scan: &[ProcessEntry],
        details: HashMap<ProcessKey, ProcessDetails>,
        desktop: Desktop,
        blacklist: Option<&VerifiedBlacklist>,
        now_ms: u64,
    ) -> Vec<Finding> {
        let version = blacklist.map_or(0, VerifiedBlacklist::version);
        let baseline = self.version.is_none();
        let mut findings = Vec::new();
        if !baseline && self.version != Some(version) {
            findings.extend(self.processes.reclassify(blacklist));
        }
        self.version = Some(version);
        findings.extend(self.processes.update(scan, details, blacklist, baseline));
        findings.extend(self.hidden.update(desktop.hidden, now_ms));
        self.screen.window_pids = desktop.window_pids;
        self.screen.shell_pid = desktop.shell_pid;
        self.look(desktop.focused.as_ref());
        findings.extend(self.focus.observe(desktop.focused, true));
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
        self.screen.focused_pid = window.map(|window| window.pid);
        self.screen.focused_name = window.and_then(|window| window.process_name.clone());
    }

    /// Um evento de captura por item cuja janela está em foco, respeitando o intervalo.
    fn captures(&mut self, now_ms: u64) -> Vec<Finding> {
        let occurrences = self.processes.occurrences();
        // O item sem programa aberto sai: a próxima abertura recomeça a contagem.
        self.schedule.retain(|item| {
            occurrences
                .iter()
                .any(|occurrence| occurrence.item == *item)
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
        findings
    }
}
