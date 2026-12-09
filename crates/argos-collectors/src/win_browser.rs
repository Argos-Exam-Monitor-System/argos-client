//! Modo Navegador no Windows (SPEC-009, 7.2): texto da barra de endereço de cada
//! janela do Chrome e do Edge, lido pela UI Automation, a interface que os
//! leitores de tela usam.
//!
//! A leitura roda em thread própria: o navegador que não responde atrasa só ela, e
//! a varredura segue sem os dados do navegador naquela volta.
//!
//! Só são pedidos o tipo, a classe, o valor e o foco de elementos da moldura do
//! navegador. O conteúdo da página nunca é percorrido: isso faria o navegador
//! ligar a acessibilidade da página, que pesa.
//!
//! O texto da barra só é o endereço da página quando ninguém está digitando nela.
//! Dois sinais dizem isso, e nenhum depende do idioma: a barra com o cursor, e o
//! ícone ao lado dela, que é um botão (informações do site) enquanto a barra mostra
//! a página e deixa de ser quando o texto é digitado. O segundo vale também na janela
//! que perdeu o foco com o texto ainda na barra.

use std::{
    collections::HashMap,
    ffi::c_void,
    sync::mpsc::{
        self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError, TrySendError,
    },
    time::{Duration, Instant},
};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Variant::{VARIANT, VT_BSTR, VariantClear};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationCondition,
    IUIAutomationElement, IUIAutomationElementArray, TreeScope_Children, UIA_ButtonControlTypeId,
    UIA_ClassNamePropertyId, UIA_ControlTypePropertyId, UIA_EditControlTypeId,
    UIA_GroupControlTypeId, UIA_HasKeyboardFocusPropertyId, UIA_PaneControlTypeId,
    UIA_ToolBarControlTypeId, UIA_ValueValuePropertyId,
};

use crate::{BrowserKind, BrowserSeen};

/// Classe da barra de endereço no Chrome e no Edge, igual em qualquer idioma.
const ADDRESS_BAR: &str = "OmniboxViewViews";
/// Classe do ícone ao lado da barra, no mesmo contêiner que ela.
const SITE_ICON: &str = "LocationIconView";
/// Quanto a varredura espera a resposta do navegador.
const WAIT: Duration = Duration::from_millis(300);
/// Resposta atrasada mais velha que isto não serve mais.
const STALE: Duration = Duration::from_secs(3);
/// Tempo-limite de cada chamada ao navegador, em milissegundos.
const CALL_TIMEOUT_MS: u32 = 1_000;
/// Tempo total de uma leitura. Passou disso, a volta fica sem dados.
const BUDGET: Duration = Duration::from_secs(2);
/// Janela sem barra (ferramentas do desenvolvedor, vídeo flutuante) só é
/// procurada de novo depois deste tempo.
const RETRY: Duration = Duration::from_secs(30);
/// Limites da busca da barra. No Chrome 158 e no Edge 158 ela está no 8º nível e
/// a busca visita cerca de 25 elementos.
const MAX_DEPTH: usize = 12;
const MAX_ELEMENTS: usize = 300;
/// Chamadas com erro toleradas em uma busca.
const MAX_FAILURES: usize = 2;
/// Tentativas de preparar a UI Automation. A primeira preparação do processo pode
/// falhar se outra thread estiver fazendo o mesmo.
const START_ATTEMPTS: usize = 5;
const START_PAUSE: Duration = Duration::from_millis(100);
/// Contêineres em que a barra nunca está: o conteúdo da página, as barras de
/// aviso e os botões da janela.
const SKIPPED: [&str; 6] = [
    "MultiContentsView",
    "SidebarContentsSplitView",
    "Chrome_WidgetWin_1",
    "Intermediate D3D Window",
    "InfoBarContainerView",
    "BrowserCaptionButtonContainer",
];

/// Janela principal de um navegador, apontada pela varredura de janelas.
#[derive(Clone, Copy)]
pub(crate) struct BrowserWindow {
    pub handle: u64,
    pub pid: u32,
    pub browser: BrowserKind,
}

/// Mantém a thread de leitura. Ela termina quando o leitor sai de escopo.
pub(crate) struct BrowserReader {
    requests: SyncSender<Vec<BrowserWindow>>,
    answers: Receiver<Option<Vec<BrowserSeen>>>,
    /// Instante do pedido que ainda não teve resposta.
    waiting: Option<Instant>,
    /// A thread de leitura terminou: o leitor tem de ser criado de novo.
    dead: bool,
}

impl BrowserReader {
    pub(crate) fn start() -> Option<Self> {
        let (requests, received) = mpsc::sync_channel(1);
        let (answer, answers) = mpsc::channel();
        std::thread::Builder::new()
            .name("argos-navegador".into())
            .spawn(move || serve(&received, &answer))
            .ok()?;
        Some(Self {
            requests,
            answers,
            waiting: None,
            dead: false,
        })
    }

    pub(crate) fn dead(&self) -> bool {
        self.dead
    }

    /// Texto da barra de cada janela. `None` quando o navegador não respondeu a
    /// tempo: a chamada espera pouco e nunca deixa dois pedidos na fila.
    pub(crate) fn read(&mut self, windows: Vec<BrowserWindow>) -> Option<Vec<BrowserSeen>> {
        if let Some(asked) = self.waiting {
            // A resposta do pedido anterior, se chegou, vale para esta volta.
            let late = match self.answers.try_recv() {
                Ok(late) => late,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => return self.died(),
            };
            self.waiting = None;
            if asked.elapsed() <= STALE && !windows.is_empty() {
                return late;
            }
        }
        if windows.is_empty() {
            return Some(Vec::new());
        }
        match self.requests.try_send(windows) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => return None,
            Err(TrySendError::Disconnected(_)) => return self.died(),
        }
        match self.answers.recv_timeout(WAIT) {
            Ok(answer) => answer,
            Err(RecvTimeoutError::Timeout) => {
                self.waiting = Some(Instant::now());
                None
            }
            Err(RecvTimeoutError::Disconnected) => self.died(),
        }
    }

    fn died(&mut self) -> Option<Vec<BrowserSeen>> {
        self.dead = true;
        None
    }
}

fn serve(requests: &Receiver<Vec<BrowserWindow>>, answers: &Sender<Option<Vec<BrowserSeen>>>) {
    // SAFETY: inicia o COM nesta thread; é desfeito antes de ela terminar.
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return;
    }
    let automation = (0..START_ATTEMPTS).find_map(|attempt| {
        if attempt > 0 {
            std::thread::sleep(START_PAUSE);
        }
        Automation::new()
    });
    // Os objetos do COM têm de sair de escopo antes de o COM ser desfeito.
    if let Some(mut automation) = automation {
        while let Ok(windows) = requests.recv() {
            if answers.send(automation.read(&windows)).is_err() {
                break;
            }
        }
    }
    // SAFETY: par do `CoInitializeEx` acima, na mesma thread.
    unsafe { CoUninitialize() };
}

/// Barra de endereço de uma janela e o ícone ao lado dela. A janela em modo
/// aplicativo não tem o ícone, nem barra em que se digite.
#[derive(Clone)]
struct Found {
    bar: IUIAutomationElement,
    icon: Option<IUIAutomationElement>,
}

/// O que já se sabe da barra de uma janela.
enum Bar {
    Found(Found),
    /// Procurada e não achada neste instante.
    Missing(Instant),
}

struct Automation {
    client: IUIAutomation2,
    everything: IUIAutomationCondition,
    /// Tipo e classe dos elementos filhos, numa chamada só. Serve também para
    /// reler o tipo do ícone.
    shape: IUIAutomationCacheRequest,
    /// Valor e foco da barra, numa chamada só.
    content: IUIAutomationCacheRequest,
    /// A busca da barra custa dezenas de chamadas; a releitura, uma.
    bars: HashMap<u64, Bar>,
}

impl Automation {
    fn new() -> Option<Self> {
        // SAFETY: o COM já foi iniciado nesta thread; os objetos criados aqui só
        // são usados nela.
        unsafe {
            let client: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
            client.SetConnectionTimeout(CALL_TIMEOUT_MS).ok()?;
            client.SetTransactionTimeout(CALL_TIMEOUT_MS).ok()?;
            let shape = client.CreateCacheRequest().ok()?;
            shape.AddProperty(UIA_ControlTypePropertyId).ok()?;
            shape.AddProperty(UIA_ClassNamePropertyId).ok()?;
            let content = client.CreateCacheRequest().ok()?;
            content.AddProperty(UIA_ValueValuePropertyId).ok()?;
            content.AddProperty(UIA_HasKeyboardFocusPropertyId).ok()?;
            Some(Self {
                everything: client.CreateTrueCondition().ok()?,
                client,
                shape,
                content,
                bars: HashMap::new(),
            })
        }
    }

    /// Toda janela recebida volta na resposta; a que não pôde ser lida volta com o
    /// texto vazio, para não ser dada por fechada.
    fn read(&mut self, windows: &[BrowserWindow]) -> Option<Vec<BrowserSeen>> {
        let started = Instant::now();
        self.bars
            .retain(|handle, _| windows.iter().any(|window| window.handle == *handle));
        let mut seen = Vec::with_capacity(windows.len());
        for window in windows {
            if started.elapsed() > BUDGET {
                return None;
            }
            let (address, editing) = self.address(window.handle).unwrap_or_default();
            seen.push(BrowserSeen {
                handle: window.handle,
                pid: window.pid,
                browser: window.browser,
                address,
                editing,
            });
        }
        Some(seen)
    }

    fn address(&mut self, handle: u64) -> Option<(String, bool)> {
        let found = match self.bars.get(&handle) {
            Some(Bar::Found(found)) => found.clone(),
            Some(Bar::Missing(since)) if since.elapsed() < RETRY => return None,
            _ => {
                let Some(found) = self.find(handle) else {
                    self.bars.insert(handle, Bar::Missing(Instant::now()));
                    return None;
                };
                self.bars.insert(handle, Bar::Found(found.clone()));
                found
            }
        };
        let content = self.content(&found);
        if content.is_none() {
            // A referência deixou de valer: a barra é procurada de novo na próxima volta.
            self.bars.remove(&handle);
        }
        content
    }

    /// Procura a barra descendo nível a nível, só por contêineres da moldura do
    /// navegador, com limite de profundidade e de elementos.
    fn find(&self, handle: u64) -> Option<Found> {
        let window = HWND(handle as usize as *mut c_void);
        // SAFETY: os objetos pertencem a esta thread; janela que já fechou só
        // devolve erro.
        let mut level = vec![unsafe { self.client.ElementFromHandle(window) }.ok()?];
        let (mut visited, mut failures) = (0usize, 0usize);
        for _ in 0..MAX_DEPTH {
            let mut next = Vec::new();
            for parent in &level {
                // SAFETY: idem; uma chamada devolve os filhos com tipo e classe.
                let children = unsafe {
                    parent.FindAllBuildCache(TreeScope_Children, &self.everything, &self.shape)
                };
                let Ok(children) = children else {
                    failures += 1;
                    if failures > MAX_FAILURES {
                        return None;
                    }
                    continue;
                };
                // SAFETY: idem; os dados lidos já vieram na chamada acima.
                let count = unsafe { children.Length() }.unwrap_or(0);
                for index in 0..count {
                    visited += 1;
                    if visited > MAX_ELEMENTS {
                        return None;
                    }
                    // SAFETY: idem.
                    let Some((child, kind, class)) = (unsafe {
                        children.GetElement(index).ok().and_then(|child| {
                            let kind = child.CachedControlType().ok()?;
                            let class = child.CachedClassName().ok()?;
                            Some((child, kind, String::from_utf16_lossy(&class)))
                        })
                    }) else {
                        continue;
                    };
                    if kind == UIA_EditControlTypeId && class == ADDRESS_BAR {
                        return Some(Found {
                            bar: child,
                            icon: sibling(&children, count, SITE_ICON),
                        });
                    }
                    let container = kind == UIA_PaneControlTypeId
                        || kind == UIA_GroupControlTypeId
                        || kind == UIA_ToolBarControlTypeId;
                    let skipped = SKIPPED.contains(&class.as_str()) || class.contains("TabStrip");
                    if container && !skipped {
                        next.push(child);
                    }
                }
            }
            if next.is_empty() {
                return None;
            }
            level = next;
        }
        None
    }

    /// Texto da barra e se ele é digitado, e não o endereço da página. O texto e o
    /// cursor vêm numa chamada só; o tipo do ícone, em outra, logo depois.
    fn content(&self, found: &Found) -> Option<(String, bool)> {
        // SAFETY: os objetos pertencem a esta thread; elemento que não existe mais
        // só devolve erro.
        unsafe {
            let fresh = found.bar.BuildUpdatedCache(&self.content).ok()?;
            let focused = fresh.CachedHasKeyboardFocus().ok()?.as_bool();
            let value = text(
                fresh
                    .GetCachedPropertyValue(UIA_ValueValuePropertyId)
                    .ok()?,
            );
            let typed = match &found.icon {
                None => false,
                Some(icon) => {
                    let icon = icon.BuildUpdatedCache(&self.shape).ok()?;
                    icon.CachedControlType().ok()? != UIA_ButtonControlTypeId
                }
            };
            Some((value, focused || typed))
        }
    }
}

/// Elemento com a classe dada entre os filhos já lidos de um contêiner.
fn sibling(
    children: &IUIAutomationElementArray,
    count: i32,
    class: &str,
) -> Option<IUIAutomationElement> {
    (0..count).find_map(|index| {
        // SAFETY: os objetos pertencem à thread que chama; a classe já veio na leitura
        // dos filhos.
        unsafe {
            let child = children.GetElement(index).ok()?;
            let found = child.CachedClassName().ok()?;
            (String::from_utf16_lossy(&found) == class).then_some(child)
        }
    })
}

/// Texto do valor devolvido; vazio quando o valor não é texto.
fn text(mut value: VARIANT) -> String {
    // SAFETY: o campo de texto só é lido quando o tipo diz que é texto; a limpeza
    // libera o que o valor guarda e ele não é usado depois.
    unsafe {
        let inner = &value.Anonymous.Anonymous;
        let text = if inner.vt == VT_BSTR {
            String::from_utf16_lossy(&inner.Anonymous.bstrVal)
        } else {
            String::new()
        };
        let _ = VariantClear(&mut value);
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_answers_at_once_when_there_is_no_browser_window() {
        let mut reader = BrowserReader::start().unwrap();
        assert!(reader.read(Vec::new()).is_some_and(|seen| seen.is_empty()));
    }

    #[test]
    fn window_that_is_not_a_browser_comes_back_without_an_address() {
        let mut reader = BrowserReader::start().unwrap();
        // Identificador que não é de janela nenhuma: a leitura não falha nem trava.
        let window = BrowserWindow {
            handle: 0x7FFF_FFF0,
            pid: 1,
            browser: BrowserKind::Chrome,
        };
        let started = Instant::now();
        let mut seen = reader.read(vec![window]);
        while seen.is_none() && started.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(50));
            seen = reader.read(vec![window]);
        }
        let seen = seen.unwrap();
        assert_eq!(seen.len(), 1);
        assert!(seen[0].address.is_empty() && !seen[0].editing);
        assert_eq!((seen[0].handle, seen[0].pid), (0x7FFF_FFF0, 1));
    }

    #[test]
    fn value_that_is_not_text_reads_as_empty() {
        assert_eq!(text(VARIANT::default()), "");
    }
}
