//! Modo Integridade sem o Windows: depurador no cliente, relógio e fuso alterados
//! e sessão bloqueada (SPEC-009, 7.3). Cada sinal sai quando a situação aparece,
//! não a cada varredura enquanto ela dura (RN-G).

use serde_json::{Map, Value};

use crate::Finding;

/// Diferença entre o relógio do computador e o contador monotônico, de uma
/// varredura para a seguinte, a partir da qual o relógio foi alterado (P-06).
pub const CLOCK_TOLERANCE_MS: u64 = 5_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeZone {
    /// Identificador do fuso no Windows. Não muda no horário de verão.
    pub id: String,
    /// Minutos a leste de Greenwich neste instante.
    pub offset_minutes: i32,
}

/// O que a varredura leu do ambiente. `None` é leitura que o sistema não entregou:
/// o estado daquele sinal fica como estava.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Integrity {
    /// Há depurador ligado ao processo do cliente.
    pub debugger: Option<bool>,
    /// A sessão do Windows está bloqueada.
    pub locked: Option<bool>,
    /// Relógio do computador, em milissegundos desde 1970.
    pub wall_ms: Option<i64>,
    pub time_zone: Option<TimeZone>,
}

/// Guarda a leitura anterior de cada sinal.
#[derive(Default)]
pub(crate) struct IntegrityTracker {
    debugger: Option<bool>,
    locked: Option<bool>,
    /// Relógio do computador e contador monotônico da leitura anterior.
    clock: Option<(i64, u64)>,
    time_zone: Option<TimeZone>,
}

impl IntegrityTracker {
    /// `now_ms` é o contador monotônico da varredura, que ninguém ajusta.
    pub(crate) fn update(&mut self, reading: Integrity, now_ms: u64) -> Vec<Finding> {
        let mut findings = Vec::new();
        if let Some(debugger) = reading.debugger {
            if debugger && self.debugger != Some(true) {
                let mut data = Map::new();
                // Sem leitura anterior, o depurador já estava ligado na partida (P-01).
                if self.debugger.is_none() {
                    data.insert("already_attached".to_owned(), Value::Bool(true));
                }
                findings.push(alert("debugger_attached", data, true));
            }
            self.debugger = Some(debugger);
        }
        if let Some(wall_ms) = reading.wall_ms {
            if let Some((last_wall, last_now)) = self.clock {
                let elapsed = i64::try_from(now_ms.saturating_sub(last_now)).unwrap_or(i64::MAX);
                let shift = wall_ms.saturating_sub(last_wall).saturating_sub(elapsed);
                if shift.unsigned_abs() > CLOCK_TOLERANCE_MS {
                    let mut data = Map::new();
                    data.insert("kind".to_owned(), "clock".into());
                    // Positivo quando o relógio foi adiantado.
                    data.insert("shift_seconds".to_owned(), rounded_seconds(shift).into());
                    findings.push(alert("clock_changed", data, true));
                }
            }
            self.clock = Some((wall_ms, now_ms));
        }
        if let Some(zone) = reading.time_zone {
            if let Some(last) = self.time_zone.as_ref().filter(|last| last.id != zone.id) {
                let mut data = Map::new();
                data.insert("kind".to_owned(), "timezone".into());
                data.insert("from".to_owned(), last.id.as_str().into());
                data.insert("to".to_owned(), zone.id.as_str().into());
                data.insert("offset_minutes_from".to_owned(), last.offset_minutes.into());
                data.insert("offset_minutes_to".to_owned(), zone.offset_minutes.into());
                findings.push(alert("clock_changed", data, true));
            }
            self.time_zone = Some(zone);
        }
        if let Some(locked) = reading.locked {
            // O desbloqueio não tem tipo de evento (P-05). Com a tela bloqueada não
            // há o que capturar.
            if locked && self.locked == Some(false) {
                findings.push(alert("windows_session_locked", Map::new(), false));
            }
            self.locked = Some(locked);
        }
        findings
    }
}

fn alert(event_type: &'static str, data: Map<String, Value>, capture: bool) -> Finding {
    Finding {
        event_type,
        data,
        capture,
    }
}

/// Milissegundos em segundos, arredondando a metade para longe do zero.
fn rounded_seconds(ms: i64) -> i64 {
    let half = if ms < 0 { -500 } else { 500 };
    ms.saturating_add(half) / 1_000
}
