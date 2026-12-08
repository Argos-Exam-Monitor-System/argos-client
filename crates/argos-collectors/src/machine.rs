//! Modos Processos e Janelas (SPEC-007): o que a máquina mostra a cada leitura.
//!
//! Linha de comando e título de janela podem trazer dado pessoal. Por isso estes
//! tipos não implementam `Debug`: o conteúdo só segue para a fila do cliente.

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

/// Leituras que os modos Processos e Janelas pedem à máquina.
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
}
