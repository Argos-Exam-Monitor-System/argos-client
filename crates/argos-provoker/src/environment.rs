//! Cenários `navegador`, `depurador`, `fuso` e `bloqueio` (SPEC-009, seção 7.7).

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use windows::Win32::Foundation::{
    CloseHandle, DBG_CONTINUE, DBG_EXCEPTION_NOT_HANDLED, EXCEPTION_BREAKPOINT, HANDLE, HWND,
    LPARAM, STATUS_WX86_BREAKPOINT, WPARAM,
};
use windows::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};
use windows::Win32::System::Diagnostics::Debug::{
    CREATE_PROCESS_DEBUG_EVENT, ContinueDebugEvent, DEBUG_EVENT, DebugActiveProcess,
    DebugActiveProcessStop, DebugSetProcessKillOnExit, EXCEPTION_DEBUG_EVENT,
    EXIT_PROCESS_DEBUG_EVENT, LOAD_DLL_DEBUG_EVENT, WaitForDebugEvent,
};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, HWND_TOP,
    IsWindowVisible, PostMessageW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow,
    SetWindowPos, WM_CLOSE,
};
use windows::core::BOOL;

use super::{
    DEFAULT_SECONDS, MAX_SECONDS, Workspace, failure, holding_page, number, system32, web_address,
};

/// Navegadores do cenário: (nome, executável na pasta de programas, opção da janela anônima).
const BROWSERS: &[(&str, &str, &str)] = &[
    (
        "chrome",
        r"Google\Chrome\Application\chrome.exe",
        "--incognito",
    ),
    (
        "edge",
        r"Microsoft\Edge\Application\msedge.exe",
        "--inprivate",
    ),
];
/// Variáveis do Windows com as pastas em que o navegador pode estar instalado.
const INSTALL_ROOTS: &[&str] = &["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"];
/// Perfil novo sem tela de boas-vindas nem serviços em segundo plano. Nome terminado
/// em `.invalid` não é procurado na rede: o endereço sintético não sai da máquina.
const BROWSER_OPTIONS: &[&str] = &[
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-sync",
    "--disable-default-apps",
    "--host-resolver-rules=MAP *.invalid ~NOTFOUND",
    "--window-position=60,60",
    "--window-size=1000,700",
    "--new-window",
];
/// Classe da janela de topo do Chrome e do Edge.
const BROWSER_FRAME: &str = "Chrome_WidgetWin_1";
/// Opção que liga a acessibilidade do conteúdo da página, como um leitor de tela faria.
const ACCESSIBLE: &str = "--force-renderer-accessibility";
const BROWSER_START: Duration = Duration::from_secs(30);
const BROWSER_CLOSE: Duration = Duration::from_secs(5);
/// Tempo para o segundo pedido de janela ser repassado ao navegador já aberto.
const HANDOFF: Duration = Duration::from_secs(15);
const STEP: Duration = Duration::from_millis(100);
/// Fuso do cenário `fuso`, e o usado quando a máquina já está nele.
const OTHER_ZONE: &str = "UTC";
const FALLBACK_ZONE: &str = "Tokyo Standard Time";
/// Espera por evento de depuração, em milissegundos.
const DEBUG_WAIT_MS: u32 = 100;
/// Tempo que o Windows dá ao processo quando o console é fechado.
const CLOSING_GRACE: Duration = Duration::from_secs(4);

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn on_interrupt(kind: u32) -> BOOL {
    INTERRUPTED.store(true, Ordering::SeqCst);
    // Fechar o console encerra o processo assim que esta função volta: segura um
    // pouco, para o cenário desfazer o que fez.
    if kind != CTRL_C_EVENT && kind != CTRL_BREAK_EVENT {
        std::thread::sleep(CLOSING_GRACE);
    }
    true.into()
}

/// Ctrl+C passa a ser pedido para o cenário terminar e desfazer o que fez.
fn watch_interrupt() {
    // SAFETY: a função registrada vive o programa todo.
    let _ = unsafe { SetConsoleCtrlHandler(Some(on_interrupt), true) };
}

fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst)
}

/// Espera o tempo dado, ou até o Ctrl+C.
fn pause(seconds: u64) {
    let end = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < end && !interrupted() {
        std::thread::sleep(STEP);
    }
}

// --- navegador ---

fn installed(relative: &str) -> Option<PathBuf> {
    INSTALL_ROOTS
        .iter()
        .filter_map(std::env::var_os)
        .map(|root| PathBuf::from(root).join(relative))
        .find(|path| path.is_file())
}

/// Busca das janelas de um processo durante a enumeração.
struct Search {
    pid: u32,
    found: Vec<HWND>,
}

unsafe extern "system" fn collect(window: HWND, parameter: LPARAM) -> BOOL {
    // SAFETY: `parameter` é o endereço do `Search` de `browser_windows`, vivo durante
    // a enumeração.
    let search = unsafe { &mut *(parameter.0 as *mut Search) };
    let mut pid = 0;
    let mut class = [0u16; 64];
    // SAFETY: os destinos vivem durante as chamadas.
    let (length, visible) = unsafe {
        GetWindowThreadProcessId(window, Some(&raw mut pid));
        (
            GetClassNameW(window, &mut class),
            IsWindowVisible(window).as_bool(),
        )
    };
    let class = String::from_utf16_lossy(&class[..usize::try_from(length).unwrap_or(0)]);
    if visible && pid == search.pid && class == BROWSER_FRAME {
        search.found.push(window);
    }
    true.into()
}

/// Janelas visíveis do navegador aberto pelo cenário.
fn browser_windows(pid: u32) -> Vec<HWND> {
    let mut search = Search {
        pid,
        found: Vec::new(),
    };
    // SAFETY: `search` vive durante a enumeração, que é síncrona.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut search as isize)) };
    search.found
}

/// Espera o navegador ter a quantidade de janelas dada.
fn wait_windows(browser: &mut Child, count: usize) -> Result<(), String> {
    let end = Instant::now() + BROWSER_START;
    while browser_windows(browser.id()).len() < count {
        if interrupted() {
            return Err("interrompido".into());
        }
        if !matches!(browser.try_wait(), Ok(None)) {
            return Err("o navegador encerrou antes de abrir a janela".into());
        }
        if Instant::now() > end {
            return Err("o navegador não abriu a janela a tempo".into());
        }
        std::thread::sleep(STEP);
    }
    Ok(())
}

/// Fecha só o navegador aberto pelo cenário: pede o fechamento das janelas e, se
/// ele não sair, encerra o processo.
fn close(browser: &mut Child) {
    // Enquanto `browser` existe o Windows não reaproveita o número do processo:
    // as janelas encontradas são dele.
    if matches!(browser.try_wait(), Ok(None)) {
        for window in browser_windows(browser.id()) {
            // SAFETY: só envia o pedido de fechar, como o botão da janela.
            let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
    }
    let end = Instant::now() + BROWSER_CLOSE;
    while Instant::now() < end {
        if !matches!(browser.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(STEP);
    }
    let _ = browser.kill();
    let _ = browser.wait();
}

/// Comando do navegador com o perfil temporário, para abrir uma janela no destino dado.
fn launcher(executable: &Path, profile: &Path, extra: &[&str], target: &OsStr) -> Command {
    let mut option = OsString::from("--user-data-dir=");
    option.push(profile);
    let mut command = Command::new(executable);
    command
        .arg(option)
        .args(BROWSER_OPTIONS)
        .args(extra)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// Segunda janela: o executável repassa o pedido ao navegador já aberto e sai.
fn second_window(mut command: Command) -> Result<(), String> {
    let mut request = command
        .spawn()
        .map_err(failure("pedir a segunda janela ao navegador"))?;
    let end = Instant::now() + HANDOFF;
    while matches!(request.try_wait(), Ok(None)) {
        if Instant::now() > end || interrupted() {
            // Não repassou: é outro navegador, aberto por este cenário. Encerra.
            let _ = request.kill();
            let _ = request.wait();
            return Err("o navegador não abriu a segunda janela".into());
        }
        std::thread::sleep(STEP);
    }
    Ok(())
}

/// Deixa a segunda janela por cima e confere que nenhuma das de trás ficou em foco.
fn put_in_front(front: HWND, behind: &[HWND]) -> Result<(), String> {
    // SAFETY: só muda a ordem e o foco de janelas do navegador aberto pelo cenário.
    unsafe {
        let _ = SetWindowPos(
            front,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        if behind.contains(&GetForegroundWindow()) {
            // O Windows pode negar o foco a quem não recebeu a última entrada do usuário.
            let _ = SetForegroundWindow(front);
            std::thread::sleep(STEP * 5);
        }
        if behind.contains(&GetForegroundWindow()) {
            return Err(
                "o Windows não deixou a segunda janela ficar na frente; a de trás continua em foco"
                    .into(),
            );
        }
    }
    Ok(())
}

/// Troca o conteúdo da página de espera de uma vez, para o navegador nunca a ler pela metade.
fn replace(page: &Path, content: &str) -> Result<(), String> {
    let fresh = page.with_extension("novo");
    std::fs::write(&fresh, content).map_err(failure("gravar a página de espera"))?;
    let mut outcome = std::fs::rename(&fresh, page);
    // O navegador pode estar lendo o arquivo neste instante.
    for _ in 0..20 {
        if outcome.is_ok() {
            break;
        }
        std::thread::sleep(STEP);
        outcome = std::fs::rename(&fresh, page);
    }
    outcome.map_err(failure("trocar a página de espera"))
}

pub fn browser(args: &[&str]) -> Result<(), String> {
    let name = *args.first().ok_or("informe o navegador: chrome ou edge")?;
    let &(_, relative, private) = BROWSERS
        .iter()
        .find(|(known, ..)| *known == name)
        .ok_or("o navegador deve ser chrome ou edge")?;
    let address = args
        .get(1)
        .and_then(|address| web_address(address))
        .ok_or("informe um endereço de página web, sem espaços")?;
    let (mut behind, mut anonymous, mut rest) = (false, false, &args[2..]);
    let mut extra = Vec::new();
    loop {
        match rest.first() {
            Some(&"atras") => behind = true,
            Some(&"anonima") if !anonymous => {
                anonymous = true;
                extra.push(private);
            }
            Some(&"acessivel") if !extra.contains(&ACCESSIBLE) => extra.push(ACCESSIBLE),
            _ => break,
        }
        rest = &rest[1..];
    }
    let seconds = number(rest, 0, DEFAULT_SECONDS, MAX_SECONDS)?;
    let executable =
        installed(relative).ok_or_else(|| format!("{name} não está instalado nesta máquina"))?;
    let workspace = Workspace::new()?;
    let profile = workspace.0.join("perfil");
    // Com `atras`, a janela abre em uma página de espera, que só vai para o endereço
    // depois que a segunda janela já está por cima.
    let page = workspace.0.join("espera.html");
    let first: OsString = if behind {
        std::fs::write(&page, holding_page(None)).map_err(failure("gravar a página de espera"))?;
        page.clone().into()
    } else {
        OsString::from(&address)
    };
    watch_interrupt();
    let mut browser = launcher(&executable, &profile, &extra, &first)
        .spawn()
        .map_err(failure("abrir o navegador"))?;
    let outcome = (|| {
        wait_windows(&mut browser, 1)?;
        println!(
            "{name} aberto com perfil temporário (pid {}){}.",
            browser.id(),
            if anonymous {
                ", em janela anônima"
            } else {
                ""
            }
        );
        if behind {
            let back = browser_windows(browser.id());
            second_window(launcher(
                &executable,
                &profile,
                &extra,
                OsStr::new("about:blank"),
            ))?;
            wait_windows(&mut browser, back.len() + 1)?;
            let front = browser_windows(browser.id())
                .into_iter()
                .find(|window| !back.contains(window))
                .ok_or("o navegador não abriu a segunda janela")?;
            put_in_front(front, &back)?;
            replace(&page, &holding_page(Some(&address)))?;
            println!("Segunda janela por cima; a de trás vai para o endereço em instantes.");
        }
        println!("Endereço aberto, por {seconds} s.");
        pause(seconds);
        Ok(())
    })();
    close(&mut browser);
    println!("{name} encerrado; o perfil temporário é apagado em seguida.");
    outcome
}

// --- depurador ---

fn release(file: HANDLE) {
    if !file.is_invalid() {
        // SAFETY: identificador entregue a este processo junto com o evento de depuração.
        let _ = unsafe { CloseHandle(file) };
    }
}

pub fn debugger(args: &[&str]) -> Result<(), String> {
    let pid = args
        .first()
        .and_then(|text| text.parse::<u32>().ok())
        // 0 e 4 são do próprio Windows.
        .filter(|pid| *pid > 4 && *pid != std::process::id())
        .ok_or("informe o número (pid) do processo a depurar")?;
    let seconds = number(args, 1, DEFAULT_SECONDS, MAX_SECONDS)?;
    watch_interrupt();
    // SAFETY: só o número do processo; o Windows recusa o que este usuário não pode depurar.
    unsafe { DebugActiveProcess(pid) }.map_err(|error| {
        format!(
            "o Windows recusou anexar o depurador ao processo {pid} ({:#x})",
            error.code().0
        )
    })?;
    // Sem isto, o processo depurado seria encerrado junto com o provocador.
    // SAFETY: vale para o processo que esta thread acabou de anexar.
    if unsafe { DebugSetProcessKillOnExit(false) }.is_err() {
        // SAFETY: solta o processo anexado acima.
        let _ = unsafe { DebugActiveProcessStop(pid) };
        return Err("o Windows não permitiu soltar o processo ao sair; nada foi feito".into());
    }
    println!("Depurador anexado ao processo {pid}, por {seconds} s.");
    let end = Instant::now() + Duration::from_secs(seconds);
    // A anexação provoca uma parada no processo: uma comum e, em programa de 32 bits,
    // outra da camada de compatibilidade.
    let (mut native, mut emulated) = (true, true);
    let mut event = DEBUG_EVENT::default();
    while Instant::now() < end && !interrupted() {
        // SAFETY: `event` vive durante a chamada. Erro aqui é a espera que venceu.
        if unsafe { WaitForDebugEvent(&raw mut event, DEBUG_WAIT_MS) }.is_err() {
            continue;
        }
        let mut status = DBG_CONTINUE;
        let mut ended = false;
        // SAFETY: o código do evento diz qual campo da união foi preenchido.
        match event.dwDebugEventCode {
            EXCEPTION_DEBUG_EVENT => {
                let code = unsafe { event.u.Exception.ExceptionRecord.ExceptionCode };
                // A parada da anexação é do depurador; qualquer outra exceção volta
                // para o programa tratar como trataria sem depurador.
                let own = (code == EXCEPTION_BREAKPOINT && std::mem::take(&mut native))
                    || (code == STATUS_WX86_BREAKPOINT && std::mem::take(&mut emulated));
                if !own {
                    status = DBG_EXCEPTION_NOT_HANDLED;
                }
            }
            CREATE_PROCESS_DEBUG_EVENT => release(unsafe { event.u.CreateProcessInfo.hFile }),
            LOAD_DLL_DEBUG_EVENT => release(unsafe { event.u.LoadDll.hFile }),
            EXIT_PROCESS_DEBUG_EVENT => ended = true,
            _ => {}
        }
        // SAFETY: libera a thread que o evento deixou parada.
        let _ = unsafe { ContinueDebugEvent(event.dwProcessId, event.dwThreadId, status) };
        if ended {
            println!("O processo {pid} encerrou por conta própria.");
            return Ok(());
        }
    }
    // SAFETY: solta o processo anexado por esta thread.
    unsafe { DebugActiveProcessStop(pid) }
        .map_err(|_| format!("não foi possível soltar o processo {pid}"))?;
    println!("Depurador solto; o processo {pid} segue em execução.");
    Ok(())
}

// --- fuso ---

/// Roda o `tzutil` do Windows e devolve o que ele escreveu.
fn zone(args: &[&str]) -> Result<String, String> {
    let output = Command::new(system32("tzutil.exe"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(failure("rodar o tzutil do Windows"))?;
    if !output.status.success() {
        return Err("o Windows recusou a leitura ou a troca do fuso".into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Identificador do fuso em uso, como o `tzutil` informa.
fn current_zone() -> Result<String, String> {
    let current = zone(&["/g"])?;
    if current.is_empty() {
        return Err("o Windows não informou o fuso atual".into());
    }
    Ok(current)
}

pub fn time_zone(args: &[&str]) -> Result<(), String> {
    let seconds = number(args, 0, DEFAULT_SECONDS, MAX_SECONDS)?;
    let current = current_zone()?;
    let other = if current.starts_with(OTHER_ZONE) {
        FALLBACK_ZONE
    } else {
        OTHER_ZONE
    };
    let restore = format!("tzutil /s \"{current}\"");
    watch_interrupt();
    zone(&["/s", other])?;
    println!("Fuso trocado de {current} para {other}, por {seconds} s.");
    println!("Se o cenário for encerrado à força, devolva o fuso com: {restore}");
    pause(seconds);
    zone(&["/s", &current]).map_err(|reason| format!("{reason}; devolva o fuso com: {restore}"))?;
    println!("Fuso devolvido: {current}.");
    Ok(())
}

// --- bloqueio ---

pub fn lock() -> Result<(), String> {
    // SAFETY: sem parâmetros; equivale a Win + L.
    unsafe { LockWorkStation() }.map_err(|_| "o Windows recusou bloquear a sessão".to_string())?;
    println!("Sessão bloqueada.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenarios_refuse_bad_arguments_without_touching_the_machine() {
        assert!(browser(&[]).is_err());
        assert!(browser(&["firefox", "exemplo.invalid"]).is_err());
        assert!(browser(&["chrome"]).is_err());
        assert!(browser(&["chrome", "--opcao"]).is_err());
        assert!(browser(&["edge", "exemplo.invalid", "atras", "9999"]).is_err());
        assert!(debugger(&[]).is_err());
        assert!(debugger(&["0"]).is_err());
        assert!(debugger(&["4"]).is_err());
        assert!(debugger(&["abc"]).is_err());
        assert!(debugger(&[&std::process::id().to_string()]).is_err());
        assert!(time_zone(&["abc"]).is_err());
        assert!(time_zone(&["9999"]).is_err());
    }

    #[test]
    fn current_time_zone_is_read() {
        // Só leitura: o identificador não é impresso nem comparado com valor fixo.
        assert!(!current_zone().unwrap().is_empty());
    }

    #[test]
    fn process_without_browser_windows_has_none() {
        assert!(browser_windows(std::process::id()).is_empty());
    }

    #[test]
    fn launcher_puts_the_profile_before_the_target() {
        let command = launcher(
            Path::new("navegador.exe"),
            Path::new(r"C:\pasta temporaria\perfil"),
            &["--incognito"],
            OsStr::new("https://exemplo.invalid/"),
        );
        let args: Vec<&OsStr> = command.get_args().collect();
        assert_eq!(
            args.first().copied(),
            Some(OsStr::new(r"--user-data-dir=C:\pasta temporaria\perfil"))
        );
        assert_eq!(
            args[args.len() - 2..],
            [
                OsStr::new("--incognito"),
                OsStr::new("https://exemplo.invalid/")
            ]
        );
    }
}
