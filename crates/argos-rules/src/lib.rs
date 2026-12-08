//! Classificador do cliente. Não usa nada do Windows (NFR-12):
//! recebe dados simples e devolve a classificação, por isso
//! compila e é testado em qualquer sistema.

use argos_common::Classification;
use argos_common::VerifiedBlacklist;
use serde_json::{Map, Value};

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
        return (Classification::Record, None);
    };
    for item in list.items() {
        let matches = match kind {
            "process_started" | "process_ended" => {
                [
                    ("name", "process_names"),
                    ("original_name", "original_names"),
                    ("signer", "signers"),
                ]
                .iter()
                .any(|(field, rule)| equal_rule(data, field, &item.rules, rule))
                    || rule_strings(&item.rules, "command_line_contains").any(|needle| {
                        !needle.is_empty()
                            && text(data, "command_line")
                                .is_some_and(|v| lower(v).contains(&lower(needle)))
                    })
            }
            "browser_extension_detected" | "vscode_extension_detected" => {
                equal_rule(data, "extension_id", &item.rules, "extension_ids")
            }
            "browser_url_changed" => text(data, "url").is_some_and(|candidate| {
                rule_strings(&item.rules, "urls").any(|prefix| {
                    !prefix.is_empty() && lower(candidate).starts_with(&lower(prefix))
                }) || url::Url::parse(candidate)
                    .ok()
                    .and_then(|url| url.host_str().map(str::to_owned))
                    .is_some_and(|host| {
                        rule_strings(&item.rules, "domains").any(|domain| {
                            !domain.is_empty()
                                && (host.eq_ignore_ascii_case(domain)
                                    || lower(&host).ends_with(&format!(".{}", lower(domain))))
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
