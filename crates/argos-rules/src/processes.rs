//! Modo Processos sem o Windows: compara duas varreduras, classifica cada processo
//! novo e junta os processos de um mesmo programa em uma instância (SPEC-007, P-12).

use std::collections::{HashMap, HashSet};

use argos_common::{Classification, VerifiedBlacklist};
use serde_json::{Map, Value};

use crate::{Finding, classify_event, cut};

/// Corte da linha de comando enviada (SPEC-007, P-03).
pub const COMMAND_LINE_LIMIT: usize = 2048;
/// Passos ao subir pelos pais: sobra para qualquer árvore real e encerra um ciclo.
const ANCESTOR_LIMIT: usize = 32;

/// Identidade de um processo: pid e instante de início. O pid sozinho é reaproveitado.
pub type ProcessKey = (u32, u64);

/// Um processo como aparece na varredura leve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessEntry {
    pub pid: u32,
    pub parent_pid: Option<u32>,
    pub name: String,
    /// Instante de início na unidade que o sistema entregar. Só é comparado.
    pub started_at: u64,
}

impl ProcessEntry {
    pub fn key(&self) -> ProcessKey {
        (self.pid, self.started_at)
    }
}

/// Dados lidos uma vez, quando o processo aparece. Ausente é `None`, nunca texto vazio.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProcessDetails {
    pub path: Option<String>,
    pub command_line: Option<String>,
    pub original_name: Option<String>,
    pub signer: Option<String>,
    /// Executável de console: não abre janela própria, usa a do terminal.
    pub console: bool,
}

/// Programa da blacklist aberto agora, com o que a decisão de captura precisa saber.
pub(crate) struct Occurrence {
    pub item: String,
    pub root: ProcessKey,
    /// Processos vivos da instância.
    pub pids: Vec<u32>,
    /// Pais do processo raiz, do mais próximo ao mais distante.
    pub ancestors: Vec<u32>,
    pub console: bool,
}

struct Tracked {
    entry: ProcessEntry,
    details: ProcessDetails,
    /// Raiz da instância a que o processo pertence.
    instance: ProcessKey,
}

struct Instance {
    /// Dados do processo raiz, usados em todos os eventos da instância.
    data: Map<String, Value>,
    item: Option<String>,
    /// Executável em minúsculas: agrupa os processos de um programa fora da blacklist.
    executable: String,
    console: bool,
    root_parent: Option<u32>,
    root_started: u64,
    members: HashSet<ProcessKey>,
    /// Quantos processos a instância já teve.
    seen: usize,
}

impl Instance {
    fn finding(&self, event_type: &'static str, flag: Option<&str>, capture: bool) -> Finding {
        let mut data = self.data.clone();
        if let Some(flag) = flag {
            data.insert(flag.to_owned(), Value::Bool(true));
        }
        if self.seen > 1 {
            data.insert("process_count".to_owned(), self.seen.into());
        }
        Finding {
            event_type,
            data,
            capture,
        }
    }
}

/// Guarda os processos vivos e as instâncias entre uma varredura e a seguinte.
#[derive(Default)]
pub(crate) struct ProcessTracker {
    alive: HashMap<ProcessKey, Tracked>,
    by_pid: HashMap<u32, ProcessKey>,
    instances: HashMap<ProcessKey, Instance>,
}

impl ProcessTracker {
    /// Processos da varredura que ainda não são conhecidos: só deles se leem os detalhes.
    pub(crate) fn unknown(&self, scan: &[ProcessEntry]) -> Vec<ProcessEntry> {
        scan.iter()
            .filter(|entry| !self.alive.contains_key(&entry.key()))
            .cloned()
            .collect()
    }

    /// Aplica uma varredura. Em `baseline`, a primeira do monitoramento, só os programas
    /// da blacklist geram evento, marcados como já abertos (P-02).
    pub(crate) fn update(
        &mut self,
        scan: &[ProcessEntry],
        mut details: HashMap<ProcessKey, ProcessDetails>,
        blacklist: Option<&VerifiedBlacklist>,
        baseline: bool,
    ) -> Vec<Finding> {
        let current: HashSet<ProcessKey> = scan.iter().map(ProcessEntry::key).collect();
        let mut started = self.unknown(scan);
        // Do mais antigo ao mais novo, para o pai entrar antes do filho.
        started.sort_by_key(|entry| (entry.started_at, entry.pid));
        let mut roots = Vec::new();
        for entry in started {
            let details = details.remove(&entry.key()).unwrap_or_default();
            if let Some(root) = self.admit(entry, details, blacklist) {
                roots.push(root);
            }
        }
        let mut findings = Vec::new();
        for root in roots {
            let Some(instance) = self.instances.get(&root) else {
                continue;
            };
            if baseline && instance.item.is_none() {
                continue;
            }
            let flag = baseline.then_some("already_running");
            findings.push(instance.finding("process_started", flag, false));
        }
        // Encerrados depois dos novos: o filho aberto por um pai que já saiu ainda o encontra.
        let mut ended: Vec<ProcessKey> = self
            .alive
            .keys()
            .filter(|key| !current.contains(key))
            .copied()
            .collect();
        ended.sort_unstable();
        findings.extend(ended.into_iter().filter_map(|key| self.retire(key)));
        findings
    }

    /// Refaz a classificação com outra versão da blacklist. Sai evento só para o
    /// programa aberto que passou a bater com um item (P-02).
    pub(crate) fn reclassify(&mut self, blacklist: Option<&VerifiedBlacklist>) -> Vec<Finding> {
        let before: HashMap<ProcessKey, Option<String>> = self
            .alive
            .iter()
            .map(|(key, tracked)| {
                let item = self
                    .instances
                    .get(&tracked.instance)
                    .and_then(|instance| instance.item.clone());
                (*key, item)
            })
            .collect();
        let mut all: Vec<(ProcessEntry, ProcessDetails)> = self
            .alive
            .drain()
            .map(|(_, tracked)| (tracked.entry, tracked.details))
            .collect();
        all.sort_by_key(|(entry, _)| (entry.started_at, entry.pid));
        self.by_pid.clear();
        self.instances.clear();
        let mut findings = Vec::new();
        for (entry, details) in all {
            let Some(root) = self.admit(entry, details, blacklist) else {
                continue;
            };
            if let Some(instance) = self.instances.get(&root)
                && instance.item.is_some()
                && before.get(&root) != Some(&instance.item)
            {
                findings.push(instance.finding("process_started", Some("already_running"), false));
            }
        }
        findings
    }

    /// Programas da blacklist abertos, em ordem estável.
    pub(crate) fn occurrences(&self) -> Vec<Occurrence> {
        let mut occurrences: Vec<Occurrence> = self
            .instances
            .iter()
            .filter_map(|(root, instance)| {
                let item = instance.item.clone()?;
                let mut pids: Vec<u32> = instance.members.iter().map(|key| key.0).collect();
                pids.sort_unstable();
                Some(Occurrence {
                    item,
                    root: *root,
                    pids,
                    ancestors: self.ancestors(instance),
                    console: instance.console,
                })
            })
            .collect();
        occurrences.sort_by_key(|occurrence| occurrence.root);
        occurrences
    }

    /// Evento de captura repetida de uma instância que continua aberta (P-08).
    pub(crate) fn still_active(&self, root: ProcessKey) -> Option<Finding> {
        self.instances
            .get(&root)
            .map(|instance| instance.finding("process_started", Some("still_active"), true))
    }

    /// Entra com um processo novo. Devolve a chave quando ele abre uma instância.
    fn admit(
        &mut self,
        entry: ProcessEntry,
        details: ProcessDetails,
        blacklist: Option<&VerifiedBlacklist>,
    ) -> Option<ProcessKey> {
        let key = entry.key();
        let data = event_data(&entry, &details);
        let item = match classify_event("process_started", &data, blacklist) {
            (Classification::Alert, item) => item,
            _ => None,
        };
        let executable = details
            .path
            .as_deref()
            .unwrap_or(&entry.name)
            .to_lowercase();
        // O pai só vale se começou antes: um pid reaproveitado aponta para outro processo.
        let parent_instance = entry
            .parent_pid
            .filter(|pid| *pid != entry.pid)
            .and_then(|pid| self.by_pid.get(&pid))
            .and_then(|parent| self.alive.get(parent))
            .filter(|parent| parent.entry.started_at <= entry.started_at)
            .map(|parent| parent.instance);
        let joined = parent_instance.filter(|root| {
            self.instances
                .get(root)
                .is_some_and(|instance| match (&item, &instance.item) {
                    (Some(own), Some(parent)) => own == parent,
                    (None, None) => executable == instance.executable,
                    _ => false,
                })
        });
        match joined.and_then(|root| self.instances.get_mut(&root)) {
            Some(instance) => {
                instance.members.insert(key);
                instance.seen += 1;
            }
            None => {
                self.instances.insert(
                    key,
                    Instance {
                        data,
                        item,
                        executable,
                        console: details.console,
                        root_parent: entry.parent_pid,
                        root_started: entry.started_at,
                        members: HashSet::from([key]),
                        seen: 1,
                    },
                );
            }
        }
        self.by_pid.insert(entry.pid, key);
        self.alive.insert(
            key,
            Tracked {
                entry,
                details,
                instance: joined.unwrap_or(key),
            },
        );
        joined.is_none().then_some(key)
    }

    /// Tira um processo encerrado. Devolve o evento quando a instância acaba.
    fn retire(&mut self, key: ProcessKey) -> Option<Finding> {
        let tracked = self.alive.remove(&key)?;
        if self.by_pid.get(&key.0) == Some(&key) {
            self.by_pid.remove(&key.0);
        }
        let instance = self.instances.get_mut(&tracked.instance)?;
        instance.members.remove(&key);
        if !instance.members.is_empty() {
            return None;
        }
        self.instances
            .remove(&tracked.instance)
            .map(|instance| instance.finding("process_ended", None, false))
    }

    fn ancestors(&self, instance: &Instance) -> Vec<u32> {
        let mut ancestors = Vec::new();
        let mut child_started = instance.root_started;
        let mut next = instance.root_parent;
        while let Some(pid) = next
            && ancestors.len() < ANCESTOR_LIMIT
            && !ancestors.contains(&pid)
        {
            let Some(parent) = self.by_pid.get(&pid).and_then(|key| self.alive.get(key)) else {
                break;
            };
            if parent.entry.started_at > child_started {
                break;
            }
            ancestors.push(pid);
            child_started = parent.entry.started_at;
            next = parent.entry.parent_pid;
        }
        ancestors
    }
}

/// `data` de `process_started` e `process_ended`. Campo ausente não entra.
fn event_data(entry: &ProcessEntry, details: &ProcessDetails) -> Map<String, Value> {
    let mut data = Map::new();
    data.insert("pid".to_owned(), entry.pid.into());
    if let Some(parent) = entry.parent_pid {
        data.insert("parent_pid".to_owned(), parent.into());
    }
    let command_line = details
        .command_line
        .as_deref()
        .map(|line| cut(line, COMMAND_LINE_LIMIT));
    for (field, value) in [
        ("name", Some(entry.name.as_str())),
        ("path", details.path.as_deref()),
        ("original_name", details.original_name.as_deref()),
        ("signer", details.signer.as_deref()),
        ("command_line", command_line.as_deref()),
    ] {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            data.insert(field.to_owned(), value.into());
        }
    }
    data
}
