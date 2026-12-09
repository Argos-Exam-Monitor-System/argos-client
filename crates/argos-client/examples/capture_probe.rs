//! Sonda do print (SPEC-013, 7.2): tira alguns prints da tela inteira e mostra só a
//! forma de cada um (largura, altura, tamanho e tempo). A imagem não é gravada nem
//! mostrada: fica só na memória e é descartada logo depois.
//!
//! Uso: `capture_probe [quantidade]` (padrão 5). Captura a tela de verdade: rode na
//! sua máquina, com o que quiser na tela. Com dois monitores, a largura mostra se os
//! dois entraram na imagem.

use std::time::Instant;

use argos_collectors::{Machine, PRINT_LIMIT, PRINT_WIDTH, WindowsMachine};

fn main() {
    let count = std::env::args()
        .nth(1)
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(5)
        .clamp(1, 50);
    let mut machine = WindowsMachine::default();
    let monitors = machine
        .devices()
        .monitors
        .map_or("?".to_owned(), |count| count.to_string());
    println!(
        "Monitores ativos: {monitors}. Limites: {PRINT_WIDTH} px de largura e {PRINT_LIMIT} bytes."
    );
    for attempt in 1..=count {
        let started = Instant::now();
        let shot = machine.capture();
        let elapsed = started.elapsed();
        match shot {
            Some(shot) => println!(
                "{attempt}: {}x{} px, {} KB, {:?}{}",
                shot.width,
                shot.height,
                shot.jpeg.len().div_ceil(1000),
                elapsed,
                if shot.jpeg.starts_with(&[0xFF, 0xD8, 0xFF]) {
                    ""
                } else {
                    " (não parece JPEG)"
                }
            ),
            None => println!("{attempt}: sem print ({elapsed:?})"),
        }
    }
}
