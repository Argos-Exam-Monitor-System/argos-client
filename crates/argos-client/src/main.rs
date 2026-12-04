//! Cliente ARGOS: o programa que roda na máquina do aluno.
//! Por enquanto só uma demonstração que junta coletor e classificador;
//! login, bandeja e envio entram nas próximas tarefas (T10, T24).

// Fora do Windows o `main` não usa o agrupamento, mas os testes usam.
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::{BTreeMap, HashMap};

use argos_collectors::ProcessInfo;

/// Blacklist de demonstração. A de verdade vem assinada no heartbeat (T24).
/// Cada termo é procurado dentro do nome do processo, sem diferenciar maiúsculas,
/// então "claude" também pega "claude-helper.exe". Termos em minúsculas.
#[cfg(windows)]
const DEMO_BLACKLIST: &[&str] = &[
    "notepad",
    "claude",
    "codex",
    "chatgpt",
    "bard",
    "perplexity",
];

/// Um programa aberto: o processo raiz e todos os que descendem dele com o mesmo item.
#[derive(Debug, PartialEq, Eq)]
struct Instance {
    root_pid: u32,
    root_name: String,
    pids: Vec<u32>,
}

/// Um alerta por item da blacklist, com as instâncias encontradas (RNF-26: o alerta é do item).
#[derive(Debug, PartialEq, Eq)]
struct ItemAlert {
    item: String,
    instances: Vec<Instance>,
}

impl ItemAlert {
    fn process_count(&self) -> usize {
        self.instances.iter().map(|i| i.pids.len()).sum()
    }
}

/// Posição do primeiro termo da blacklist contido no nome do processo.
fn matching_item(name: &str, blacklist: &[&str]) -> Option<usize> {
    let name = name.to_lowercase();
    blacklist.iter().position(|term| name.contains(term))
}

/// Junta os processos que bateram em cada item. Um processo cujo pai bateu no mesmo
/// item é filho dele; os que sobram são as raízes, uma por instância do programa.
fn group_alerts(processes: &[ProcessInfo], blacklist: &[&str]) -> Vec<ItemAlert> {
    let matched: HashMap<u32, (usize, &ProcessInfo)> = processes
        .iter()
        .filter_map(|p| matching_item(&p.name, blacklist).map(|item| (p.pid, (item, p))))
        .collect();

    // Sobe pelos pais enquanto forem do mesmo item. O limite de passos evita laço
    // se o Windows reaproveitar um pid e a cadeia de pais fechar um ciclo.
    let root_of = |pid: u32, item: usize| -> u32 {
        let mut current = pid;
        for _ in 0..matched.len() {
            let parent = matched[&current]
                .1
                .parent_pid
                .filter(|pp| *pp != current && matched.get(pp).is_some_and(|m| m.0 == item));
            match parent {
                Some(pp) => current = pp,
                None => break,
            }
        }
        current
    };

    let mut by_item: BTreeMap<usize, BTreeMap<u32, Vec<u32>>> = BTreeMap::new();
    for (&pid, &(item, _)) in &matched {
        by_item
            .entry(item)
            .or_default()
            .entry(root_of(pid, item))
            .or_default()
            .push(pid);
    }

    by_item
        .into_iter()
        .map(|(item, roots)| ItemAlert {
            item: blacklist[item].to_string(),
            instances: roots
                .into_iter()
                .map(|(root_pid, mut pids)| {
                    pids.sort_unstable();
                    Instance {
                        root_pid,
                        root_name: matched[&root_pid].1.name.clone(),
                        pids,
                    }
                })
                .collect(),
        })
        .collect()
}

#[cfg(windows)]
fn main() {
    use argos_collectors::{ProcessCollector, WindowsProcesses};
    use argos_common::Classification;
    use argos_rules::classify;

    let processes = match WindowsProcesses.list() {
        Ok(processes) => processes,
        Err(error) => {
            eprintln!("ARGOS: {error}");
            std::process::exit(1);
        }
    };

    for alert in group_alerts(&processes, DEMO_BLACKLIST) {
        if classify(true) != Classification::Alert {
            continue;
        }
        println!(
            "ALERTA: {} ({} instância(s), {} processo(s))",
            alert.item,
            alert.instances.len(),
            alert.process_count()
        );
        for instance in &alert.instances {
            println!(
                "  - {} (pid {}): {} processo(s) {:?}",
                instance.root_name,
                instance.root_pid,
                instance.pids.len(),
                instance.pids
            );
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("O cliente ARGOS só roda no Windows.");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, name: &str, parent: Option<u32>) -> ProcessInfo {
        ProcessInfo {
            pid,
            name: name.to_string(),
            parent_pid: parent,
        }
    }

    #[test]
    fn electron_children_become_one_instance() {
        let processes = vec![
            proc(1, "explorer.exe", None),
            proc(10, "claude.exe", Some(1)),
            proc(11, "claude.exe", Some(10)),
            proc(12, "claude.exe", Some(10)),
            proc(13, "claude.exe", Some(11)),
        ];

        let alerts = group_alerts(&processes, &["claude"]);

        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].instances.len(), 1);
        assert_eq!(alerts[0].instances[0].root_pid, 10);
        assert_eq!(alerts[0].instances[0].pids, vec![10, 11, 12, 13]);
    }

    #[test]
    fn separate_trees_are_separate_instances_of_the_same_alert() {
        let processes = vec![
            proc(10, "claude.exe", Some(1)),
            proc(11, "claude.exe", Some(10)),
            proc(20, "Code.exe", Some(1)),
            proc(21, "claude.exe", Some(20)),
        ];

        let alerts = group_alerts(&processes, &["claude"]);

        assert_eq!(alerts.len(), 1);
        let roots: Vec<u32> = alerts[0].instances.iter().map(|i| i.root_pid).collect();
        assert_eq!(roots, vec![10, 21]);
        assert_eq!(alerts[0].process_count(), 3);
    }

    #[test]
    fn different_items_give_different_alerts() {
        let processes = vec![
            proc(10, "codex.exe", Some(1)),
            proc(11, "codex-windows-sandbox-service.exe", Some(10)),
            proc(20, "claude.exe", Some(1)),
        ];

        let alerts = group_alerts(&processes, &["claude", "codex"]);

        let items: Vec<&str> = alerts.iter().map(|a| a.item.as_str()).collect();
        assert_eq!(items, vec!["claude", "codex"]);
        assert_eq!(alerts[1].instances[0].pids, vec![10, 11]);
    }

    #[test]
    fn parent_cycle_from_reused_pids_does_not_hang() {
        let processes = vec![
            proc(10, "claude.exe", Some(11)),
            proc(11, "claude.exe", Some(10)),
        ];

        let alerts = group_alerts(&processes, &["claude"]);

        assert_eq!(alerts[0].process_count(), 2);
    }

    #[test]
    fn nothing_matched_gives_no_alert() {
        let processes = vec![proc(1, "explorer.exe", None)];

        assert!(group_alerts(&processes, &["claude"]).is_empty());
    }
}
