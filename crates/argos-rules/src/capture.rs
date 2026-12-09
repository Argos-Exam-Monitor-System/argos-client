//! Quando um alerta pede captura de tela (SPEC-007, P-11; RNF-26).
//!
//! O alerta de abertura sai sem print. A captura sai quando a janela do item está
//! em foco, no máximo uma a cada 2 minutos por ocorrência. Não há tempo de espera.

use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::hash::Hash;

use crate::processes::Occurrence;

/// Intervalo mínimo entre capturas da mesma ocorrência (RNF-26).
pub const CAPTURE_INTERVAL_MS: u64 = 120_000;

/// Terminal padrão do Windows 11: hospeda programas de console sem ser pai deles.
const TERMINAL: &str = "WindowsTerminal.exe";

/// O que a decisão precisa saber da tela neste instante.
#[derive(Default)]
pub(crate) struct Screen {
    /// Janela em primeiro plano.
    pub focused_handle: Option<u64>,
    /// Dono da janela em primeiro plano.
    pub focused_pid: Option<u32>,
    pub focused_name: Option<String>,
    /// Processos que têm alguma janela visível.
    pub window_pids: HashSet<u32>,
    /// Processo do Explorer, que é pai de quase tudo e por isso não conta.
    pub shell_pid: Option<u32>,
}

/// Diz se a janela em foco pertence ao programa da blacklist:
/// 1. é a janela de um processo dele;
/// 2. ele é de console e não tem janela: é a do ancestral mais próximo que tenha uma;
/// 3. ele é de console e nenhum ancestral tem janela: é a do Windows Terminal.
///
/// As regras 2 e 3 valem só para programa de console. Um programa com interface
/// própria aberto a partir de um terminal ainda vai criar a sua janela; contar a do
/// terminal geraria um print sem o programa e gastaria o intervalo.
pub(crate) fn in_focus(occurrence: &Occurrence, screen: &Screen) -> bool {
    let Some(focused) = screen.focused_pid else {
        return false;
    };
    if occurrence.pids.contains(&focused) {
        return true;
    }
    let has_window = occurrence
        .pids
        .iter()
        .any(|pid| screen.window_pids.contains(pid));
    if !occurrence.console || has_window {
        return false;
    }
    for ancestor in &occurrence.ancestors {
        if Some(*ancestor) == screen.shell_pid {
            break;
        }
        if screen.window_pids.contains(ancestor) {
            return *ancestor == focused;
        }
    }
    screen
        .focused_name
        .as_deref()
        .is_some_and(|name| name.eq_ignore_ascii_case(TERMINAL))
}

/// Instante da última captura de cada ocorrência, pela chave que a identifica:
/// o item da blacklist, para programas e páginas, ou a janela, para janela oculta.
pub(crate) struct CaptureSchedule<K> {
    last: HashMap<K, u64>,
}

impl<K> Default for CaptureSchedule<K> {
    fn default() -> Self {
        Self {
            last: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash> CaptureSchedule<K> {
    /// Diz se a captura pode sair agora e, se puder, marca o instante. A primeira
    /// captura de uma ocorrência sempre pode.
    pub(crate) fn take(&mut self, key: K, now_ms: u64) -> bool {
        match self.last.entry(key) {
            Entry::Vacant(first) => {
                first.insert(now_ms);
                true
            }
            Entry::Occupied(mut last) => {
                let due = now_ms.saturating_sub(*last.get()) >= CAPTURE_INTERVAL_MS;
                if due {
                    last.insert(now_ms);
                }
                due
            }
        }
    }

    /// Diz se a ocorrência já teve captura.
    pub(crate) fn contains(&self, key: &K) -> bool {
        self.last.contains_key(key)
    }

    /// Esquece as ocorrências que terminaram: uma nova abertura recomeça a contagem.
    pub(crate) fn retain(&mut self, keep: impl Fn(&K) -> bool) {
        self.last.retain(|key, _| keep(key));
    }
}
