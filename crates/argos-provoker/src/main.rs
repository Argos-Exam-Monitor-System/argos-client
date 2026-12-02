//! Provocador: simula as colas numa máquina de teste, um cenário por vez,
//! para conferir se o cliente gera o evento esperado.
//! Uso: `argos-provoker <cenário>`. Os cenários entram junto com cada modo (T11, T18, T31).

use std::process::ExitCode;

/// Cenários disponíveis: (nome, o que ele simula).
const SCENARIOS: &[(&str, &str)] = &[];

fn main() -> ExitCode {
    let scenario = std::env::args().nth(1);

    match scenario.as_deref() {
        None | Some("--help") => {
            print_usage();
            ExitCode::SUCCESS
        }
        Some(name) => {
            eprintln!("Cenário desconhecido: {name}");
            print_usage();
            ExitCode::FAILURE
        }
    }
}

fn print_usage() {
    println!("Uso: argos-provoker <cenário>");
    println!();
    if SCENARIOS.is_empty() {
        println!("Nenhum cenário ainda: eles entram junto com cada modo do cliente.");
    }
    for (name, description) in SCENARIOS {
        println!("  {name:<20} {description}");
    }
}
