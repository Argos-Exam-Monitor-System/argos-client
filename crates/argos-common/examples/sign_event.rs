//! Adaptador de teste da T16, sem rede ou persistência. Dados e chave entram por stdin.
//! Não instalar no cliente distribuído ou usar como interface de monitoramento.
use argos_common::{EventHmacInput, EventSigner};
use serde::Deserialize;
use std::io::{self, Read};

#[derive(Deserialize)]
struct Input {
    key_base64: String,
    previous_hmac: String,
    event: EventHmacInput,
}

fn sign() -> Result<String, ()> {
    let mut input = String::new();
    io::stdin()
        .take(1_048_577)
        .read_to_string(&mut input)
        .map_err(|_| ())?;
    if input.len() > 1_048_576 {
        return Err(());
    }
    let input: Input = serde_json::from_str(&input).map_err(|_| ())?;
    EventSigner::from_base64(&input.key_base64)
        .map_err(|_| ())?
        .sign(&input.previous_hmac, &input.event)
        .map_err(|_| ())
}

fn main() -> std::process::ExitCode {
    match sign() {
        Ok(hmac) => {
            println!("{hmac}");
            std::process::ExitCode::SUCCESS
        }
        Err(()) => {
            eprintln!("Entrada de teste incompatível com o contrato HMAC.");
            std::process::ExitCode::FAILURE
        }
    }
}
