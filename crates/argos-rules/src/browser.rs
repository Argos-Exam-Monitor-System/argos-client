//! Modo Navegador sem o Windows: transforma o texto da barra de endereço em
//! endereço, decide quando a mudança vira evento e quando o alerta pede captura
//! (SPEC-009, 7.2 e 7.6).

use std::collections::{HashMap, HashSet};

use argos_common::{Classification, VerifiedBlacklist};
use serde_json::{Map, Value};

use crate::capture::CaptureSchedule;
use crate::{Finding, classify_event, cut};

/// Corte do endereço enviado (SPEC-009, P-03).
pub const URL_LIMIT: usize = 2048;

/// Protocolos que o navegador mostra sem `//`.
const PLAIN_SCHEMES: [&str; 4] = ["about:", "blob:", "data:", "view-source:"];

/// Caracteres que o navegador mostra sem codificar e que a API não aceita soltos
/// num endereço. Sem codificá-los, ela não acha o domínio e a classificação diverge.
const UNSAFE: [char; 11] = ['"', '<', '>', '\\', '^', '`', '{', '|', '}', '[', ']'];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Browser {
    Chrome,
    Edge,
}

impl Browser {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chrome => "chrome",
            Self::Edge => "edge",
        }
    }
}

/// Janela do navegador como a varredura a leu. Sem `Debug`: o texto da barra pode
/// trazer dado pessoal.
#[derive(Clone, PartialEq, Eq)]
pub struct BrowserWindow {
    pub handle: u64,
    pub pid: u32,
    pub browser: Browser,
    /// Texto da barra de endereço, como o navegador mostra.
    pub address: String,
    /// O texto é o que a pessoa digita, não a página: a barra está com o cursor, ou
    /// ficou com texto digitado que não virou página.
    pub editing: bool,
}

/// Endereço da página a partir do texto da barra, ou `None` quando o texto não
/// forma endereço. O texto segue como o navegador mostra, para o termo da
/// blacklist poder ser escrito como a pessoa o vê: só entra o protocolo que falta
/// e sai o que não deve seguir.
pub fn normalize(address: &str) -> Option<String> {
    let shown = address.trim();
    if shown.chars().any(char::is_control) {
        return None;
    }
    // O trecho depois de `#` costuma carregar credencial de sessão (P-03).
    let shown = shown.split('#').next().filter(|shown| !shown.is_empty())?;
    let complete = if has_scheme(shown) {
        shown.to_owned()
    } else if local_path(shown) {
        // Arquivo do computador aparece só com o caminho.
        format!("file:///{shown}")
    } else {
        // Chrome e Edge escondem o protocolo das páginas comuns.
        format!("https://{shown}")
    };
    // A leitura recusa o que não é endereço, como um texto digitado e deixado na barra.
    let parsed = url::Url::parse(&complete).ok()?;
    let complete = if parsed.username().is_empty() && parsed.password().is_none() {
        complete
    } else {
        without_credentials(&complete)?
    };
    Some(shorten(&encode(&complete)))
}

fn has_scheme(text: &str) -> bool {
    let lowered = text.to_ascii_lowercase();
    PLAIN_SCHEMES
        .iter()
        .any(|scheme| lowered.starts_with(scheme))
        || text.split_once("://").is_some_and(|(scheme, _)| {
            scheme.starts_with(|first: char| first.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        })
}

/// Caminho de arquivo do Windows, como `C:/pasta/arquivo.html`.
fn local_path(text: &str) -> bool {
    matches!(
        text.as_bytes(),
        [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic()
    )
}

/// Posição em que termina o servidor (`protocolo://servidor`); zero sem `//`.
fn server_end(address: &str) -> usize {
    address.split_once("://").map_or(0, |(scheme, rest)| {
        scheme.len() + 3 + rest.find(['/', '?', '\\']).unwrap_or(rest.len())
    })
}

/// Tira `usuario:senha@` do servidor. Sem achar onde tirar, a leitura é descartada.
fn without_credentials(address: &str) -> Option<String> {
    let (server, rest) = address.split_at(server_end(address));
    let (scheme, authority) = server.split_once("://")?;
    let (_, host) = authority.rsplit_once('@')?;
    Some(format!("{scheme}://{host}{rest}"))
}

/// Codifica, depois do servidor, os espaços e os caracteres de `UNSAFE`.
fn encode(address: &str) -> String {
    // O servidor fica como está: o colchete do IPv6 faz parte dele.
    let (server, rest) = address.split_at(server_end(address));
    let mut encoded = String::with_capacity(address.len());
    encoded.push_str(server);
    for c in rest.chars() {
        if c.is_whitespace() || UNSAFE.contains(&c) {
            let mut buffer = [0; 4];
            for byte in c.encode_utf8(&mut buffer).bytes() {
                encoded.push_str(&format!("%{byte:02X}"));
            }
        } else {
            encoded.push(c);
        }
    }
    encoded
}

fn shorten(address: &str) -> String {
    let mut short = cut(address, URL_LIMIT);
    // O corte não pode deixar um `%XX` pela metade.
    if short.len() < address.len()
        && let Some(position) = short.rfind('%')
        && short.len() - position < 3
    {
        short.truncate(position);
    }
    short
}

/// Janela e processo: o identificador da janela sozinho é reaproveitado.
pub(crate) type WindowKey = (u64, u32);

/// O que decide o pedido de captura de um alerta de endereço: a janela em foco,
/// a última captura de cada item da blacklist e o instante.
pub(crate) struct Capture<'a> {
    pub focused: Option<u64>,
    pub schedule: &'a mut CaptureSchedule<String>,
    pub now_ms: u64,
}

/// Página aberta em uma janela: o último endereço enviado para ela.
struct Page {
    browser: Browser,
    url: String,
    /// Item da blacklist com que o endereço bate.
    item: Option<String>,
}

impl Page {
    fn data(&self, pid: u32) -> Map<String, Value> {
        let mut data = Map::new();
        data.insert("browser".to_owned(), self.browser.as_str().into());
        data.insert("url".to_owned(), self.url.as_str().into());
        data.insert("pid".to_owned(), pid.into());
        data
    }

    fn classify(&mut self, pid: u32, blacklist: Option<&VerifiedBlacklist>) {
        self.item = match classify_event("browser_url_changed", &self.data(pid), blacklist) {
            (Classification::Alert, item) => item,
            _ => None,
        };
    }

    fn finding(&self, key: WindowKey, flag: Option<&str>, focused: bool, capture: bool) -> Finding {
        let mut data = self.data(key.1);
        for flag in [focused.then_some("focused"), flag].into_iter().flatten() {
            data.insert(flag.to_owned(), Value::Bool(true));
        }
        Finding {
            event_type: "browser_url_changed",
            data,
            capture,
        }
    }

    /// Evento do endereço novo. O alerta sai na hora; a captura vai junto quando a
    /// janela está em foco e o intervalo do item permite.
    fn announce(&self, key: WindowKey, already_open: bool, capture: &mut Capture) -> Finding {
        let focused = capture.focused == Some(key.0);
        let asks = focused
            && self
                .item
                .as_ref()
                .is_some_and(|item| capture.schedule.take(item.clone(), capture.now_ms));
        self.finding(key, already_open.then_some("already_open"), focused, asks)
    }
}

/// Guarda o endereço de cada janela entre uma leitura e a seguinte.
#[derive(Default)]
pub(crate) struct BrowserTracker {
    pages: HashMap<WindowKey, Page>,
    /// Já houve leitura. A primeira é a de partida: as páginas saem como já abertas.
    started: bool,
}

impl BrowserTracker {
    /// Recebe as janelas lidas. Sai um evento por janela cujo endereço difere do
    /// último enviado; fechar a janela não gera evento (RN-B).
    pub(crate) fn update(
        &mut self,
        windows: Vec<BrowserWindow>,
        blacklist: Option<&VerifiedBlacklist>,
        capture: &mut Capture,
    ) -> Vec<Finding> {
        let baseline = !self.started;
        self.started = true;
        let mut findings = Vec::new();
        let mut present = HashSet::new();
        for window in windows {
            let key = (window.handle, window.pid);
            // Barra em edição ou sem endereço: a janela fica com o que já tinha (RN-D).
            if !present.insert(key) || window.editing {
                continue;
            }
            let Some(url) = normalize(&window.address) else {
                continue;
            };
            if self.pages.get(&key).is_some_and(|page| page.url == url) {
                continue;
            }
            let mut page = Page {
                browser: window.browser,
                url,
                item: None,
            };
            page.classify(key.1, blacklist);
            findings.push(page.announce(key, baseline, capture));
            self.pages.insert(key, page);
        }
        self.pages.retain(|key, _| present.contains(key));
        findings
    }

    /// Refaz a classificação com outra versão da blacklist. Sai evento só para a
    /// página aberta que passou a bater com um item.
    pub(crate) fn reclassify(
        &mut self,
        blacklist: Option<&VerifiedBlacklist>,
        capture: &mut Capture,
    ) -> Vec<Finding> {
        let mut keys: Vec<WindowKey> = self.pages.keys().copied().collect();
        keys.sort_unstable();
        let mut findings = Vec::new();
        for key in keys {
            let Some(page) = self.pages.get_mut(&key) else {
                continue;
            };
            let before = page.item.take();
            page.classify(key.1, blacklist);
            if page.item.is_some() && page.item != before {
                findings.push(page.announce(key, true, capture));
            }
        }
        findings
    }

    /// Páginas da blacklist abertas, em ordem estável, com o item de cada uma.
    pub(crate) fn alerts(&self) -> Vec<(WindowKey, String)> {
        let mut alerts: Vec<(WindowKey, String)> = self
            .pages
            .iter()
            .filter_map(|(key, page)| Some((*key, page.item.clone()?)))
            .collect();
        alerts.sort_unstable();
        alerts
    }

    /// Evento de captura de uma página da blacklist que continua aberta e em foco.
    pub(crate) fn still_active(&self, key: WindowKey) -> Option<Finding> {
        self.pages
            .get(&key)
            .map(|page| page.finding(key, Some("still_active"), true, true))
    }
}
