//! Provocador: simula as colas numa máquina de teste, um cenário por vez,
//! para conferir se o cliente gera o evento esperado.
//! Uso: `argos-provoker <cenário>`. Os cenários entram junto com cada modo (T11, T18, T31).
//!
//! Cada cenário só cria processos e janelas próprios, em pasta temporária, e apaga
//! o que criou ao terminar. Nenhum encerra ou bloqueia outro programa.

use std::{
    env, fs,
    path::PathBuf,
    process::{Child, Command, ExitCode},
    time::Duration,
};

#[cfg(windows)]
mod window;

/// Cenários disponíveis: (uso, o que ele simula).
const SCENARIOS: &[(&str, &str)] = &[
    (
        "programa <nome.exe> [segundos] [filhos]",
        "Abre uma cópia de si mesmo com o nome dado; com filhos, a cópia abre processos filhos",
    ),
    (
        "renomeado [segundos]",
        "Abre uma cópia do ping.exe do Windows com outro nome de arquivo",
    ),
    (
        "cli-ia [sintetico] [segundos]",
        "Abre um processo sem janela com o trecho de uma regra na linha de comando",
    ),
    (
        "janela-oculta [monitor] [segundos]",
        "Abre uma janela fora da captura de tela, em posição conhecida",
    ),
    (
        "titulo [segundos]",
        "Abre uma janela em foco e alterna dois títulos",
    ),
];

const DEFAULT_SECONDS: u64 = 10;
/// Tetos para o cenário continuar inofensivo.
const MAX_SECONDS: u64 = 600;
const MAX_CHILDREN: u32 = 16;
/// Argumento interno: o processo só espera e sai.
const SLEEP: &str = "--dormir";
/// Trecho da regra do catálogo e o trecho da blacklist sintética do `argos-mock`.
const CATALOG_FRAGMENT: &str = "@anthropic-ai/claude-code";
const SYNTHETIC_FRAGMENT: &str = "@synthetic/cli";
/// Nome do arquivo no cenário `renomeado`; o nome original segue no recurso de versão.
#[cfg(windows)]
const RENAMED: &str = "argos-renomeado.exe";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let rest: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    let outcome = match args.first().map(String::as_str) {
        None | Some("--help") => {
            print_usage();
            return ExitCode::SUCCESS;
        }
        Some(SLEEP) => sleep(&rest),
        Some("programa") => program(&rest),
        Some("renomeado") => renamed(&rest),
        Some("cli-ia") => cli(&rest),
        Some("janela-oculta") => hidden_window(&rest),
        Some("titulo") => title(&rest),
        Some(name) => {
            eprintln!("Cenário desconhecido: {name}");
            print_usage();
            return ExitCode::FAILURE;
        }
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("Cenário não executado: {reason}");
            ExitCode::FAILURE
        }
    }
}

fn print_usage() {
    println!("Uso: argos-provoker <cenário>");
    println!();
    for (usage, description) in SCENARIOS {
        println!("  {usage}");
        println!("      {description}");
    }
}

/// Número opcional na posição dada, dentro do teto.
fn number(args: &[&str], index: usize, default: u64, max: u64) -> Result<u64, String> {
    match args.get(index) {
        None => Ok(default),
        Some(text) => text
            .parse::<u64>()
            .ok()
            .filter(|value| *value <= max)
            .ok_or_else(|| format!("\"{text}\" não é um número de 0 a {max}")),
    }
}

/// Só o nome do arquivo, sem pasta, terminado em `.exe`.
fn valid_name(name: &str) -> bool {
    let stem = name.to_ascii_lowercase();
    stem.len() > 4
        && stem.ends_with(".exe")
        && !name.contains(['\\', '/', ':', '"', '<', '>', '|', '?', '*'])
        && !name.starts_with('.')
}

fn failure(action: &str) -> impl Fn(std::io::Error) -> String {
    move |error| format!("{action}: {error}")
}

/// Pasta temporária só deste processo, apagada ao sair de escopo.
struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Result<Self, String> {
        let directory = env::temp_dir().join(format!("argos-provoker-{}", std::process::id()));
        fs::create_dir_all(&directory).map_err(failure("criar a pasta temporária"))?;
        Ok(Self(directory))
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        // O Windows pode segurar o executável por um instante depois que o processo sai.
        for _ in 0..20 {
            if fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        eprintln!("Não foi possível apagar {}", self.0.display());
    }
}

fn wait(mut child: Child, what: &str) -> Result<(), String> {
    child.wait().map_err(failure("esperar o processo"))?;
    println!("{what} encerrado.");
    Ok(())
}

/// Modo interno: abre os filhos pedidos, espera e sai. O que vier depois é ignorado.
fn sleep(args: &[&str]) -> Result<(), String> {
    let seconds = number(args, 0, DEFAULT_SECONDS, MAX_SECONDS)?;
    let children = number(args, 1, 0, u64::from(MAX_CHILDREN))?;
    let executable = env::current_exe().map_err(failure("localizar o executável"))?;
    let mut spawned = Vec::new();
    for _ in 0..children {
        let child = Command::new(&executable)
            .args([SLEEP, &seconds.to_string()])
            .spawn()
            .map_err(failure("abrir o processo filho"))?;
        spawned.push(child);
    }
    std::thread::sleep(Duration::from_secs(seconds));
    for mut child in spawned {
        let _ = child.wait();
    }
    Ok(())
}

fn program(args: &[&str]) -> Result<(), String> {
    let name = *args.first().ok_or("informe o nome do executável")?;
    if !valid_name(name) {
        return Err("o nome deve ser só o arquivo, terminado em .exe".into());
    }
    let seconds = number(args, 1, DEFAULT_SECONDS, MAX_SECONDS)?;
    let children = number(args, 2, 0, u64::from(MAX_CHILDREN))?;
    let workspace = Workspace::new()?;
    let copy = workspace.0.join(name);
    let executable = env::current_exe().map_err(failure("localizar o executável"))?;
    fs::copy(executable, &copy).map_err(failure("copiar o executável"))?;
    let child = Command::new(&copy)
        .args([SLEEP, &seconds.to_string(), &children.to_string()])
        .spawn()
        .map_err(failure("abrir o processo"))?;
    println!(
        "Processo {name} aberto (pid {}), com {children} filho(s), por {seconds} s.",
        child.id()
    );
    wait(child, name)
}

#[cfg(windows)]
fn renamed(args: &[&str]) -> Result<(), String> {
    let seconds = number(args, 0, DEFAULT_SECONDS, MAX_SECONDS)?;
    let root = env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let source = PathBuf::from(root).join("System32").join("PING.EXE");
    let workspace = Workspace::new()?;
    let copy = workspace.0.join(RENAMED);
    fs::copy(source, &copy).map_err(failure("copiar o executável do Windows"))?;
    // Uma resposta por segundo do próprio computador: inofensivo e dura o tempo pedido.
    let child = Command::new(&copy)
        .args(["-n", &(seconds + 1).to_string(), "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(failure("abrir o processo"))?;
    println!(
        "Cópia do ping.exe aberta como {RENAMED} (pid {}), por {seconds} s.",
        child.id()
    );
    wait(child, RENAMED)
}

fn cli(args: &[&str]) -> Result<(), String> {
    // O trecho não vem da linha de comando: assim só o processo aberto o carrega.
    let (fragment, rest) = match args.first() {
        Some(&"sintetico") => (SYNTHETIC_FRAGMENT, &args[1..]),
        _ => (CATALOG_FRAGMENT, args),
    };
    let seconds = number(rest, 0, DEFAULT_SECONDS, MAX_SECONDS)?;
    let executable = env::current_exe().map_err(failure("localizar o executável"))?;
    let child = Command::new(executable)
        .args([SLEEP, &seconds.to_string(), "0", fragment])
        .spawn()
        .map_err(failure("abrir o processo"))?;
    println!(
        "Processo sem janela aberto (pid {}) com \"{fragment}\" na linha de comando, por {seconds} s.",
        child.id()
    );
    wait(child, "Processo")
}

#[cfg(windows)]
fn hidden_window(args: &[&str]) -> Result<(), String> {
    let (monitor_only, rest) = match args.first() {
        Some(&"monitor") => (true, &args[1..]),
        _ => (false, args),
    };
    window::hidden(monitor_only, number(rest, 0, DEFAULT_SECONDS, MAX_SECONDS)?)
}

#[cfg(windows)]
fn title(args: &[&str]) -> Result<(), String> {
    window::titles(number(args, 0, DEFAULT_SECONDS, MAX_SECONDS)?)
}

#[cfg(not(windows))]
fn renamed(_: &[&str]) -> Result<(), String> {
    Err("este cenário só roda no Windows".into())
}

#[cfg(not(windows))]
fn hidden_window(_: &[&str]) -> Result<(), String> {
    Err("este cenário só roda no Windows".into())
}

#[cfg(not(windows))]
fn title(_: &[&str]) -> Result<(), String> {
    Err("este cenário só roda no Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_must_be_a_plain_executable_file_name() {
        assert!(valid_name("synthetic-ai.exe"));
        assert!(valid_name("AnyDesk.EXE"));
        for name in [
            "",
            ".exe",
            "programa",
            "programa.txt",
            r"..\programa.exe",
            "pasta/programa.exe",
            "C:programa.exe",
            "a*.exe",
        ] {
            assert!(!valid_name(name), "{name}");
        }
    }

    #[test]
    fn numbers_have_a_default_and_a_ceiling() {
        assert_eq!(number(&[], 0, 10, 600), Ok(10));
        assert_eq!(number(&["3"], 0, 10, 600), Ok(3));
        assert_eq!(number(&["x", "7"], 1, 10, 600), Ok(7));
        assert!(number(&["601"], 0, 10, 600).is_err());
        assert!(number(&["-1"], 0, 10, 600).is_err());
        assert!(number(&["abc"], 0, 10, 600).is_err());
    }

    #[test]
    fn scenarios_refuse_bad_arguments_without_creating_anything() {
        assert!(program(&[]).is_err());
        assert!(program(&[r"C:\Windows\System32\cmd.exe"]).is_err());
        assert!(program(&["synthetic.exe", "9999"]).is_err());
        assert!(program(&["synthetic.exe", "1", "99"]).is_err());
        assert!(cli(&["sintetico", "abc"]).is_err());
        assert!(sleep(&["abc"]).is_err());
    }

    #[test]
    fn sleeping_process_waits_and_leaves() {
        assert_eq!(sleep(&["0"]), Ok(()));
        // Argumentos a mais, como o trecho da regra, são ignorados.
        assert_eq!(sleep(&["0", "0", SYNTHETIC_FRAGMENT]), Ok(()));
    }

    #[test]
    fn workspace_is_removed_when_the_scenario_ends() {
        let workspace = Workspace::new().unwrap();
        let directory = workspace.0.clone();
        fs::write(directory.join("synthetic.txt"), "synthetic").unwrap();
        assert!(directory.exists());
        drop(workspace);
        assert!(!directory.exists());
    }
}
