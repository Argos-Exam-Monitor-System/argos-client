//! Provocador: simula as colas numa máquina de teste, um cenário por vez,
//! para conferir se o cliente gera o evento esperado.
//! Uso: `argos-provoker <cenário>`. Os cenários entram junto com cada modo (T11, T18, T31).
//!
//! Os cenários de programa, de janela e de navegador só criam processos e janelas
//! próprios, em pasta temporária, e apagam o que criaram ao terminar. Três mexem fora
//! disso, pelo tempo pedido, e desfazem o que fizeram: `depurador` anexa-se ao processo
//! indicado e solta sem encerrá-lo, `fuso` troca o fuso do Windows e devolve o
//! anterior, e `bloqueio` bloqueia a sessão.

use std::{
    env, fs,
    path::PathBuf,
    process::{Child, Command, ExitCode},
    time::Duration,
};

#[cfg(windows)]
mod environment;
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
    (
        "navegador <chrome|edge> <endereço> [atras] [anonima] [acessivel] [segundos]",
        "Abre o navegador com perfil temporário no endereço dado; com atras, o endereço aparece em uma janela que está atrás de outra; acessivel liga a acessibilidade da página, para o controle do ensaio",
    ),
    (
        "depurador <pid> [segundos]",
        "Anexa-se como depurador ao processo indicado e solta, sem encerrá-lo",
    ),
    (
        "fuso [segundos]",
        "Troca o fuso do Windows e devolve o anterior ao terminar",
    ),
    ("bloqueio", "Bloqueia a sessão do Windows, como Win + L"),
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
/// Maior endereço aceito no cenário `navegador`.
#[cfg(any(windows, test))]
const ADDRESS_LIMIT: usize = 2048;
/// Com `atras`, de quantos em quantos segundos a página de espera se recarrega.
#[cfg(any(windows, test))]
const RELOAD_SECONDS: u64 = 1;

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
        Some("navegador") => browser(&rest),
        Some("depurador") => debugger(&rest),
        Some("fuso") => time_zone(&rest),
        Some("bloqueio") => lock(&rest),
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

/// Programa que vem com o Windows, pelo caminho completo.
#[cfg(windows)]
fn system32(name: &str) -> PathBuf {
    let root = env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    PathBuf::from(root).join("System32").join(name)
}

/// Endereço de página web, pronto para a linha de comando do navegador. Sem
/// protocolo, entra `https://`.
#[cfg(any(windows, test))]
fn web_address(address: &str) -> Option<String> {
    let plain = !address.is_empty()
        && address.len() <= ADDRESS_LIMIT
        // `-` e `/` no começo seriam lidos pelo navegador como opção, e não como endereço.
        && !address.starts_with(['-', '/'])
        && !address.chars().any(|character| {
            character.is_whitespace()
                || character.is_control()
                || matches!(character, '"' | '\'' | '<' | '>' | '`')
        });
    if !plain {
        return None;
    }
    let lower = address.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Some(address.to_owned());
    }
    // O que vier depois de `:` no nome do servidor só pode ser a porta: fica de fora
    // o que tem outro protocolo, como `file:` e `javascript:`.
    let server = address.split(['/', '?', '#']).next().unwrap_or_default();
    let port = match server.split_once(':') {
        None => true,
        Some((name, port)) => {
            !name.is_empty() && !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit())
        }
    };
    (!server.is_empty() && port).then(|| format!("https://{address}"))
}

/// Página que o cenário `navegador ... atras` abre primeiro. Sem destino, recarrega a si
/// mesma; com destino, vai para ele. O provocador troca uma pela outra quando a segunda
/// janela já está por cima.
#[cfg(any(windows, test))]
fn holding_page(target: Option<&str>) -> String {
    let refresh = match target {
        None => RELOAD_SECONDS.to_string(),
        // `web_address` já recusou aspas e sinais de marcação.
        Some(address) => format!("0;url={}", address.replace('&', "&amp;")),
    };
    format!(
        "<!doctype html>\n<meta charset=\"utf-8\">\n<title>ARGOS provocador</title>\n\
         <meta http-equiv=\"refresh\" content=\"{refresh}\">\n\
         <p>ARGOS provocador: esta janela espera a outra ficar por cima.</p>\n"
    )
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
        // O Windows pode segurar o executável por um instante depois que o processo sai;
        // o navegador, o perfil por alguns segundos.
        for _ in 0..80 {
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
    let source = system32("PING.EXE");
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

#[cfg(windows)]
fn browser(args: &[&str]) -> Result<(), String> {
    environment::browser(args)
}

#[cfg(windows)]
fn debugger(args: &[&str]) -> Result<(), String> {
    environment::debugger(args)
}

#[cfg(windows)]
fn time_zone(args: &[&str]) -> Result<(), String> {
    environment::time_zone(args)
}

#[cfg(windows)]
fn lock(_: &[&str]) -> Result<(), String> {
    environment::lock()
}

#[cfg(not(windows))]
fn renamed(_: &[&str]) -> Result<(), String> {
    Err("este cenário só roda no Windows".into())
}

#[cfg(not(windows))]
fn browser(_: &[&str]) -> Result<(), String> {
    Err("este cenário só roda no Windows".into())
}

#[cfg(not(windows))]
fn debugger(_: &[&str]) -> Result<(), String> {
    Err("este cenário só roda no Windows".into())
}

#[cfg(not(windows))]
fn time_zone(_: &[&str]) -> Result<(), String> {
    Err("este cenário só roda no Windows".into())
}

#[cfg(not(windows))]
fn lock(_: &[&str]) -> Result<(), String> {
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
    fn address_goes_to_the_browser_only_as_a_web_page() {
        for (given, expected) in [
            ("exemplo.invalid", "https://exemplo.invalid"),
            (
                "child.synthetic.invalid/chat?q=1&r=2",
                "https://child.synthetic.invalid/chat?q=1&r=2",
            ),
            ("exemplo.invalid:8080/a", "https://exemplo.invalid:8080/a"),
            ("http://exemplo.invalid/a", "http://exemplo.invalid/a"),
            ("HTTPS://exemplo.invalid", "HTTPS://exemplo.invalid"),
        ] {
            assert_eq!(web_address(given).as_deref(), Some(expected), "{given}");
        }
        for refused in [
            "",
            "--incognito",
            "-x",
            "/opcao",
            "exemplo.invalid/a b",
            "exemplo.invalid/\"a",
            "exemplo.invalid/<a>",
            "javascript:alert(1)",
            "file:///C:/synthetic.txt",
            "data:text/html,synthetic",
            "usuario:senha@exemplo.invalid",
            ":8080",
            "exemplo.invalid:",
        ] {
            assert_eq!(web_address(refused), None, "{refused}");
        }
        assert_eq!(web_address(&"a".repeat(ADDRESS_LIMIT + 1)), None);
    }

    #[test]
    fn holding_page_waits_and_then_goes_to_the_address() {
        assert!(holding_page(None).contains(&format!("content=\"{RELOAD_SECONDS}\"")));
        assert!(
            holding_page(Some("https://exemplo.invalid/a?b=1&c=2"))
                .contains("content=\"0;url=https://exemplo.invalid/a?b=1&amp;c=2\"")
        );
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
