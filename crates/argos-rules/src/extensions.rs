//! Modo Extensões sem o Windows: compara as extensões presentes agora com as da
//! leitura anterior (SPEC-009, 7.4). Vale a habilitada, no navegador, e a
//! instalada, no VS Code.

use std::collections::{HashMap, HashSet};

use argos_common::{Classification, VerifiedBlacklist};
use serde_json::{Map, Value};

use crate::browser::Browser;
use crate::{Finding, classify_event, insert_text};

/// De onde a extensão do navegador veio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionSource {
    /// Loja do navegador.
    Store,
    /// Pasta carregada em modo desenvolvedor.
    Developer,
    /// Carregada pela linha de comando do navegador.
    CommandLine,
    /// Instalada por outro programa ou por política.
    External,
}

impl ExtensionSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Store => "store",
            Self::Developer => "developer",
            Self::CommandLine => "command_line",
            Self::External => "external",
        }
    }
}

/// Onde a extensão está.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionPlace {
    Browser {
        browser: Browser,
        source: ExtensionSource,
    },
    VsCode,
}

/// Extensão presente agora.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extension {
    pub place: ExtensionPlace,
    /// Id da loja, no navegador; `editor.nome`, no VS Code.
    pub id: String,
    pub name: Option<String>,
    pub version: Option<String>,
}

impl Extension {
    /// A mesma extensão em dois perfis do navegador conta uma vez. O id do VS Code
    /// não diferencia maiúsculas.
    fn key(&self) -> ExtensionKey {
        match self.place {
            ExtensionPlace::Browser { browser, .. } => (Some(browser), self.id.clone()),
            ExtensionPlace::VsCode => (None, self.id.to_lowercase()),
        }
    }

    fn event_type(&self) -> &'static str {
        match self.place {
            ExtensionPlace::Browser { .. } => "browser_extension_detected",
            ExtensionPlace::VsCode => "vscode_extension_detected",
        }
    }

    fn data(&self) -> Map<String, Value> {
        let mut data = Map::new();
        if let ExtensionPlace::Browser { browser, .. } = self.place {
            data.insert("browser".to_owned(), browser.as_str().into());
        }
        data.insert("extension_id".to_owned(), self.id.as_str().into());
        insert_text(&mut data, "name", self.name.as_deref());
        insert_text(&mut data, "version", self.version.as_deref());
        if let ExtensionPlace::Browser { source, .. } = self.place {
            data.insert("source".to_owned(), source.as_str().into());
        }
        data
    }

    fn item(&self, blacklist: Option<&VerifiedBlacklist>) -> Option<String> {
        match classify_event(self.event_type(), &self.data(), blacklist) {
            (Classification::Alert, item) => item,
            _ => None,
        }
    }
}

type ExtensionKey = (Option<Browser>, String);

struct Known {
    extension: Extension,
    /// Item da blacklist com que o id bate.
    item: Option<String>,
}

impl Known {
    /// A extensão da blacklist é alerta e pede captura no próprio evento (P-04).
    fn finding(&self, already_installed: bool) -> Finding {
        let mut data = self.extension.data();
        if already_installed {
            data.insert("already_installed".to_owned(), Value::Bool(true));
        }
        Finding {
            event_type: self.extension.event_type(),
            data,
            capture: self.item.is_some(),
        }
    }
}

/// Guarda as extensões presentes entre uma leitura e a seguinte.
#[derive(Default)]
pub(crate) struct ExtensionTracker {
    known: HashMap<ExtensionKey, Known>,
    /// Já houve leitura. Na primeira só a extensão da blacklist gera evento (P-01).
    started: bool,
}

impl ExtensionTracker {
    /// Recebe as extensões presentes. A que não estava e passou a estar gera evento;
    /// a que saiu não gera, e se voltar é nova.
    pub(crate) fn update(
        &mut self,
        extensions: Vec<Extension>,
        blacklist: Option<&VerifiedBlacklist>,
    ) -> Vec<Finding> {
        let baseline = !self.started;
        self.started = true;
        let mut findings = Vec::new();
        let mut present = HashSet::new();
        for extension in extensions {
            let key = extension.key();
            if !present.insert(key.clone()) {
                continue;
            }
            if let Some(known) = self.known.get_mut(&key) {
                // Atualização de versão não é extensão nova.
                known.extension = extension;
                continue;
            }
            let item = extension.item(blacklist);
            let known = Known { extension, item };
            if !baseline || known.item.is_some() {
                findings.push(known.finding(baseline));
            }
            self.known.insert(key, known);
        }
        self.known.retain(|key, _| present.contains(key));
        findings
    }

    /// Refaz a classificação com outra versão da blacklist. Sai evento só para a
    /// extensão presente que passou a bater com um item.
    pub(crate) fn reclassify(&mut self, blacklist: Option<&VerifiedBlacklist>) -> Vec<Finding> {
        let mut keys: Vec<ExtensionKey> = self.known.keys().cloned().collect();
        keys.sort_unstable();
        let mut findings = Vec::new();
        for key in keys {
            let Some(known) = self.known.get_mut(&key) else {
                continue;
            };
            let before = known.item.take();
            known.item = known.extension.item(blacklist);
            if known.item.is_some() && known.item != before {
                findings.push(known.finding(true));
            }
        }
        findings
    }
}
