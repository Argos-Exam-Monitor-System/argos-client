//! O que a máquina mostra a cada leitura dos modos de coleta (SPEC-007 e SPEC-009).
//!
//! Linha de comando, título de janela e endereço do navegador podem trazer dado
//! pessoal. Por isso os tipos que os carregam não implementam `Debug`: o conteúdo
//! só segue para a fila do cliente.

use std::collections::HashSet;

use crate::CollectError;

/// Processo na varredura leve: só o que o sistema entrega sem abrir o processo.
#[derive(Clone, PartialEq, Eq)]
pub struct ProcessSeen {
    pub pid: u32,
    pub parent_pid: Option<u32>,
    pub name: String,
    /// Instante de criação, na unidade do sistema. Com o pid, identifica o processo.
    pub started_at: u64,
}

/// Dados lidos só do processo novo. O que o sistema não entrega fica vazio.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ProcessFacts {
    pub path: Option<String>,
    pub command_line: Option<String>,
    /// Nome original gravado no recurso de versão do executável.
    pub original_name: Option<String>,
    /// Executável de console, que roda dentro da janela de um terminal.
    pub console: bool,
}

/// Janela em foco.
#[derive(Clone, PartialEq, Eq)]
pub struct WindowSeen {
    pub handle: u64,
    pub pid: u32,
    pub process_name: Option<String>,
    pub title: String,
}

/// Janela visível que pediu para ficar fora da captura de tela.
#[derive(Clone, PartialEq, Eq)]
pub struct ConcealedWindow {
    pub handle: u64,
    pub pid: u32,
    pub process_name: Option<String>,
    pub path: Option<String>,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// Valor informado pelo sistema: 0x1 (só no monitor) ou 0x11 (fora da captura).
    pub affinity: u32,
}

/// Janelas na varredura.
#[derive(Clone, Default)]
pub struct DesktopSeen {
    pub focused: Option<WindowSeen>,
    pub concealed: Vec<ConcealedWindow>,
    /// Processos que têm janela visível, minimizada ou não.
    pub window_pids: HashSet<u32>,
    /// Processo da área de trabalho (Explorer).
    pub shell_pid: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrowserKind {
    Chrome,
    Edge,
}

impl BrowserKind {
    /// Navegador pelo nome do executável, o do arquivo ou o original.
    pub fn of(executable: &str) -> Option<Self> {
        if executable.eq_ignore_ascii_case("chrome.exe") {
            Some(Self::Chrome)
        } else if executable.eq_ignore_ascii_case("msedge.exe") {
            Some(Self::Edge)
        } else {
            None
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chrome => "chrome",
            Self::Edge => "edge",
        }
    }
}

/// Janela do Chrome ou do Edge com o texto da barra de endereço.
#[derive(Clone, PartialEq, Eq)]
pub struct BrowserSeen {
    pub handle: u64,
    pub pid: u32,
    pub browser: BrowserKind,
    /// Texto da barra como o navegador mostra; vazio quando não pôde ser lido.
    pub address: String,
    /// O texto é o que a pessoa digita, e não o endereço da página: a barra está com
    /// o cursor, ou ficou com texto digitado que não virou página.
    pub editing: bool,
}

/// Fuso horário configurado no Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeZoneSeen {
    /// Identificador do fuso; não muda no horário de verão.
    pub id: String,
    /// Minutos a leste de Greenwich neste instante.
    pub offset_minutes: i32,
}

/// Sinais de integridade. `None` é o que o sistema não entregou nesta leitura.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntegritySeen {
    /// Há depurador ligado a este processo.
    pub debugger: Option<bool>,
    /// A sessão do Windows está bloqueada.
    pub locked: Option<bool>,
    /// Relógio do computador, em milissegundos desde 1970.
    pub wall_ms: Option<i64>,
    pub time_zone: Option<TimeZoneSeen>,
}

/// De onde a extensão do navegador veio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionOrigin {
    Store,
    /// Pasta carregada em modo desenvolvedor.
    Developer,
    CommandLine,
    /// Instalada por outro programa ou por política.
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionHost {
    Browser {
        browser: BrowserKind,
        origin: ExtensionOrigin,
    },
    VsCode,
}

/// Extensão habilitada no navegador ou instalada no VS Code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionSeen {
    pub host: ExtensionHost,
    /// Id da loja, no navegador; `editor.nome`, no VS Code.
    pub id: String,
    pub name: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveBusSeen {
    Usb,
    /// Cartão de memória.
    Sd,
    Other,
}

/// Unidade de armazenamento ligada por fora. Só a letra, o tipo e a ligação:
/// rótulo, número de série, tamanho e conteúdo não são lidos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriveSeen {
    pub letter: char,
    /// Mídia removível (pendrive, cartão); senão, disco fixo ligado por fora.
    pub removable: bool,
    pub bus: DriveBusSeen,
}

/// Dispositivos externos. `None` é o que o sistema não entregou nesta leitura.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DevicesSeen {
    /// Saídas de vídeo ativas, contando a tela duplicada.
    pub monitors: Option<u32>,
    pub drives: Option<Vec<DriveSeen>>,
}

/// Largura máxima do print, em pixels (RNF-28).
pub const PRINT_WIDTH: u32 = 1920;
/// Tamanho máximo do print, em bytes: 2 MB contados como 2.000.000, como no
/// Serviço de Evidências (RNF-28; argos-evidence, SPEC-001, P-01).
pub const PRINT_LIMIT: usize = 2_000_000;
/// Qualidades do JPEG, da preferida à última tentativa antes de desistir do print
/// (SPEC-013, P-02).
pub const PRINT_QUALITIES: [f32; 5] = [0.8, 0.7, 0.6, 0.5, 0.4];

/// Print da tela inteira, em JPEG. Sem `Debug`: a imagem é a tela do aluno.
#[derive(Clone, PartialEq, Eq)]
pub struct Screenshot {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Leituras que os modos de coleta pedem à máquina.
pub trait Machine: Send {
    /// Lista leve de todos os processos.
    fn processes(&mut self) -> Result<Vec<ProcessSeen>, CollectError>;
    /// Dados dos processos novos, na ordem recebida; vazio para o que já saiu ou
    /// não pode ser aberto.
    fn facts(&mut self, processes: &[ProcessSeen]) -> Vec<ProcessFacts>;
    /// Janela em foco, janelas ocultas da captura e processos com janela.
    fn desktop(&mut self) -> DesktopSeen;
    /// Só a janela em foco, para o aviso de troca de foco.
    fn focused(&mut self) -> Option<WindowSeen>;
    /// Janelas do Chrome e do Edge com o texto da barra de endereço. `None` quando
    /// o navegador não respondeu a tempo: a chamada não espera por ele.
    fn browsers(&mut self) -> Option<Vec<BrowserSeen>>;
    /// Depurador, sessão do Windows, relógio e fuso.
    fn integrity(&mut self) -> IntegritySeen;
    /// Extensões habilitadas no Chrome e no Edge e instaladas no VS Code. `None`
    /// quando um arquivo ainda não pôde ser lido: a próxima chamada tenta de novo.
    fn extensions(&mut self) -> Option<Vec<ExtensionSeen>>;
    /// Monitores ativos e unidades de armazenamento ligadas por fora.
    fn devices(&mut self) -> DevicesSeen;
    /// Print de todos os monitores numa imagem só. `None` quando a tela não pôde ser
    /// copiada (área de trabalho segura, sessão bloqueada) ou o JPEG não coube no
    /// limite: o evento segue sem print.
    fn capture(&mut self) -> Option<Screenshot>;
}
