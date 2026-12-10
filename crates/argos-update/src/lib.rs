//! Atualizador do cliente ARGOS (SPEC-015, D-04, P-18 a P-22).
//!
//! O `argos-update.exe` é instalado pelo MSI ao lado do cliente e roda como SYSTEM, pela
//! tarefa agendada `\ARGOS\Atualizar`, no login de qualquer usuário. Em cada volta ele
//! procura o arquivo de versão assinado, baixa o MSI novo, confere tamanho e SHA-256 e,
//! sem prova em andamento em nenhuma sessão, fecha os clientes, instala e reabre.
//!
//! A lógica da volta ([`flow`]) não conhece o Windows: a máquina entra pela trait
//! [`flow::Host`], e os testes usam uma máquina falsa.

pub mod fetch;
pub mod flow;
pub mod log;
#[cfg(windows)]
pub mod system;
pub mod task;
