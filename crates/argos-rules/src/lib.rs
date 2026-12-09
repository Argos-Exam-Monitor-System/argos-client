//! Classificador do cliente. Não usa nada do Windows (NFR-12):
//! recebe dados simples e devolve a classificação, por isso
//! compila e é testado em qualquer sistema.

use argos_common::Classification;
use argos_common::VerifiedBlacklist;
use serde_json::{Map, Value};

mod browser;
mod capture;
mod devices;
mod embedded;
mod extensions;
mod integrity;
mod modes;
mod processes;
mod windows;

// Os modos (SPEC-007 e SPEC-009) entram por `Modes`; o resto é interno.
pub use browser::{Browser, BrowserWindow, URL_LIMIT, normalize};
pub use capture::CAPTURE_INTERVAL_MS;
pub use devices::{Devices, Drive, DriveBus, DriveKind};
pub use extensions::{Extension, ExtensionPlace, ExtensionSource};
pub use integrity::{CLOCK_TOLERANCE_MS, Integrity, TimeZone};
pub use modes::{Desktop, Modes, Readings};
pub use processes::{COMMAND_LINE_LIMIT, ProcessDetails, ProcessEntry, ProcessKey};
pub use windows::{FocusedWindow, HiddenWindow, TITLE_LIMIT};

/// Achado de um modo de coleta, pronto para virar evento.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub event_type: &'static str,
    pub data: Map<String, Value>,
    /// O evento pede uma captura de tela. Quem captura é a T25.
    pub capture: bool,
}

/// Corta o texto em `limit` caracteres, sem partir um caractere no meio.
pub(crate) fn cut(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// Põe o campo de texto em `data`. Ausente ou vazio não entra.
pub(crate) fn insert_text(data: &mut Map<String, Value>, field: &str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        data.insert(field.to_owned(), value.into());
    }
}

pub const GENERAL_SIGNALS: &[&str] = &[
    "window_hidden_from_capture",
    "virtual_machine_detected",
    "network_changed",
    "proxy_changed",
    "monitor_connected",
    "client_tampering_detected",
    "clock_changed",
    "windows_session_locked",
    "windows_session_switched",
    "debugger_attached",
];

/// Classificação da observação, antes de assinar e persistir. Sem chamadas de sistema.
pub fn classify_event(
    kind: &str,
    data: &Map<String, Value>,
    blacklist: Option<&VerifiedBlacklist>,
) -> (Classification, Option<String>) {
    if GENERAL_SIGNALS.contains(&kind) {
        return (Classification::Alert, None);
    }
    let Some(list) = blacklist else {
        // Sem nenhuma blacklist válida valem só os sinais gerais embutidos (PT-PD-13).
        if matches!(kind, "process_started" | "process_ended")
            && let Some(name) = embedded::matching(data)
        {
            return (Classification::Alert, Some(name.to_owned()));
        }
        return (Classification::Record, None);
    };
    for item in list.items() {
        let matches = match kind {
            "process_started" | "process_ended" => process_matches(data, &item.rules),
            "browser_extension_detected" | "vscode_extension_detected" => {
                equal_rule(data, "extension_id", &item.rules, "extension_ids")
            }
            // `urls` é termo contido no endereço, não começo dele (SPEC-009, D-03).
            "browser_url_changed" => text(data, "url").is_some_and(|candidate| {
                rule_strings(&item.rules, "urls")
                    .any(|term| !term.is_empty() && lower(candidate).contains(&lower(term)))
                    || url::Url::parse(candidate)
                        .ok()
                        .and_then(|url| url.host_str().map(|host| lower(without_final_dot(host))))
                        .is_some_and(|host| {
                            rule_strings(&item.rules, "domains").any(|domain| {
                                let domain = lower(without_final_dot(domain));
                                !domain.is_empty()
                                    && (host == domain || host.ends_with(&format!(".{domain}")))
                            })
                        })
            }),
            _ => false,
        };
        if matches {
            return (Classification::Alert, Some(item.name.clone()));
        }
    }
    (Classification::Record, None)
}

/// Regras de processo de um item: nome, nome original, assinante e trecho da linha de comando.
pub(crate) fn process_matches(data: &Map<String, Value>, rules: &Value) -> bool {
    [
        ("name", "process_names"),
        ("original_name", "original_names"),
        ("signer", "signers"),
    ]
    .iter()
    .any(|(field, rule)| equal_rule(data, field, rules, rule))
        || rule_strings(rules, "command_line_contains").any(|needle| {
            !needle.is_empty()
                && text(data, "command_line").is_some_and(|v| lower(v).contains(&lower(needle)))
        })
}

fn text<'a>(data: &'a Map<String, Value>, field: &str) -> Option<&'a str> {
    data.get(field)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}
fn rule_strings<'a>(rules: &'a Value, field: &str) -> impl Iterator<Item = &'a str> {
    rules
        .get(field)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}
fn equal_rule(data: &Map<String, Value>, field: &str, rules: &Value, rule: &str) -> bool {
    text(data, field).is_some_and(|candidate| {
        rule_strings(rules, rule).any(|value| case_equal(candidate, value))
    })
}
/// Domínio sem o ponto final: `chatgpt.com.` é o mesmo site que `chatgpt.com`
/// (SPEC-009, D-03). Tira um ponto só, como a API.
fn without_final_dot(host: &str) -> &str {
    host.strip_suffix('.').unwrap_or(host)
}
fn lower(value: &str) -> String {
    value.to_lowercase()
}
// String.equalsIgnoreCase da API usa mapeamento simples, inclusive sigma/İ.
fn case_equal(a: &str, b: &str) -> bool {
    fn upper(c: char) -> char {
        let mut chars = c.to_uppercase();
        let first = chars.next().unwrap_or(c);
        if chars.next().is_some() { c } else { first }
    }
    fn lower_one(c: char) -> char {
        c.to_lowercase().next().unwrap_or(c)
    }
    let mut left = a.chars();
    let mut right = b.chars();
    loop {
        match (left.next(), right.next()) {
            (None, None) => return true,
            (Some(a), Some(b))
                if a == b || upper(a) == upper(b) || lower_one(upper(a)) == lower_one(upper(b)) => {
            }
            _ => return false,
        }
    }
}

/// Item da blacklist vira alerta; qualquer outro achado vira registro (RN-13).
pub fn classify(on_blacklist: bool) -> Classification {
    if on_blacklist {
        Classification::Alert
    } else {
        Classification::Record
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_case_comparison_matches_java_simple_mapping() {
        assert!(case_equal("ΟΣ", "ος"));
        assert!(case_equal("I", "İ"));
        assert!(!case_equal("ß", "ss"));
    }

    #[test]
    fn blacklist_item_becomes_alert() {
        assert_eq!(classify(true), Classification::Alert);
    }

    #[test]
    fn other_item_becomes_record() {
        assert_eq!(classify(false), Classification::Record);
    }
}
