//! Classificador do cliente. Não usa nada do Windows (NFR-12):
//! recebe dados simples e devolve a classificação, por isso
//! compila e é testado em qualquer sistema.

use argos_common::Classification;

/// Item da blacklist vira alerta; qualquer outro achado vira registro (RN-13).
pub fn classify(on_blacklist: bool) -> Classification {
    if on_blacklist == true {
        Classification::Alert
    } else {
        Classification::Record
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blacklist_item_becomes_alert() {
        assert_eq!(classify(true), Classification::Alert);
    }

    #[test]
    fn other_item_becomes_record() {
        assert_eq!(classify(false), Classification::Record);
    }
}
