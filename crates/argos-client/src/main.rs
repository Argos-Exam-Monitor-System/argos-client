//! Cliente ARGOS: o programa que roda na máquina do aluno.
//! Por enquanto só uma demonstração que junta coletor e classificador;
//! login, bandeja e envio entram nas próximas tarefas (T10, T24).

mod demo;
mod login;
mod service_link;
mod session;
mod web;

#[cfg(windows)]
fn main() {
    demo::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("O cliente ARGOS só roda no Windows.");
}
