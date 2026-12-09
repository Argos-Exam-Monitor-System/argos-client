//! Ensaio dos modos da SPEC-009 (endereço do navegador, integridade, extensões e
//! dispositivos): o mesmo `Agent` e o mesmo `Monitor` da bandeja, coletores reais do
//! Windows, `argos-mock` no lugar da API e o provocador abrindo o Chrome e o Edge com
//! perfil temporário em endereços sintéticos. Não distribuir com o MSI.
//!
//! Uso: `cargo run -p argos-client --example environment_probe -- <argos-provoker.exe>`
//!
//! A saída traz tipo, classificação, item e nomes dos campos de cada evento. O endereço
//! só é impresso quando é do próprio ensaio (servidor terminado em `.invalid`); o que
//! vier de outras janelas, extensões e unidades da máquina aparece só como contagem.

#[cfg(windows)]
mod common;

#[cfg(not(windows))]
fn main() {
    eprintln!("O ensaio só roda no Windows.");
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    tokio::runtime::Runtime::new()?.block_on(probe::run())
}

#[cfg(windows)]
mod probe {
    use std::{
        collections::BTreeMap,
        path::Path,
        process::Stdio,
        time::{Duration, Instant},
    };

    use argos_client::monitor::Monitor;
    use argos_collectors::{BrowserKind, BrowserSeen, ExtensionHost, Machine, WindowsMachine};
    use argos_common::*;
    use base64::Engine;
    use tokio::process::Command;

    use super::common::{
        Outcome, Rehearsal, background, check, data, fields, is_alert, kind, provoker_path, text,
    };

    /// Navegadores do ensaio: (nome no provocador e no evento, executável).
    const BROWSERS: &[(&str, &str)] = &[("chrome", "chrome.exe"), ("edge", "msedge.exe")];
    /// Valores de `data` que não trazem dado da máquina e ajudam a ler o resultado.
    const PLAIN_KEYS: &[&str] = &[
        "focused",
        "already_open",
        "still_active",
        "already_attached",
        "already_connected",
        "kind",
        "monitors",
        "previous",
    ];
    const STEP: Duration = Duration::from_millis(200);
    /// Espera pela janela do navegador aberto pelo provocador.
    const WINDOW_WAIT: Duration = Duration::from_secs(40);
    /// Tempo de cada medição do custo da varredura.
    const MEASURE: Duration = Duration::from_secs(8);

    /// Resultado do ensaio: o que falhou e o que não pôde ser verificado.
    #[derive(Default)]
    struct Verdict {
        failed: u32,
        unverified: u32,
    }

    impl Verdict {
        fn check(&mut self, what: &str, passed: bool) {
            if !check(what, passed) {
                self.failed += 1;
            }
        }

        fn skip(&mut self, what: &str, reason: &str) {
            println!("  -> NÃO VERIFICADO: {what} ({reason})");
            self.unverified += 1;
        }
    }

    /// Endereço criado pelo ensaio: servidor terminado em `.invalid`.
    fn synthetic(address: &str) -> bool {
        let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
        let server = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let name = server.split(':').next().unwrap_or_default();
        name.to_ascii_lowercase().ends_with(".invalid")
    }

    /// Uma linha por evento do ensaio; o resto da máquina vira contagem.
    fn summarize(title: &str, events: &[ClientEvent]) {
        println!("\n== {title}");
        let mut others: BTreeMap<(String, bool), u32> = BTreeMap::new();
        for event in events {
            let address = text(event, "url").filter(|address| synthetic(address));
            let signal = !kind(event).starts_with("browser_")
                && !kind(event).starts_with("process_")
                && !kind(event).starts_with("window_")
                && !kind(event).starts_with("vscode_");
            if address.is_none() && !signal {
                *others
                    .entry((kind(event).to_owned(), is_alert(event)))
                    .or_default() += 1;
                continue;
            }
            let mut line = format!(
                "  {} | {} | item={}",
                kind(event),
                if is_alert(event) {
                    "alerta"
                } else {
                    "registro"
                },
                event.fields.blacklist_item.as_deref().unwrap_or("-"),
            );
            if let Some(address) = address {
                line.push_str(&format!(
                    " | {} | {address}",
                    text(event, "browser").unwrap_or("?")
                ));
            }
            for key in PLAIN_KEYS {
                let value = data(event, key);
                if !value.is_null() {
                    line.push_str(&format!(" | {key}={value}"));
                }
            }
            println!("{line} | campos={:?}", fields(event));
        }
        for ((kind, alert), count) in others {
            println!(
                "  (resto da máquina) {kind} {} x{count}",
                if alert { "alerta" } else { "registro" }
            );
        }
        if events.is_empty() {
            println!("  nenhum evento");
        }
    }

    /// Eventos de mudança de endereço do navegador dado cujo endereço sintético termina
    /// como pedido. O evento de captura repetida (`still_active`) fica de fora: não é
    /// outra mudança.
    fn pages<'a>(events: &'a [ClientEvent], browser: &str, ending: &str) -> Vec<&'a ClientEvent> {
        addressed(events, browser, ending)
            .into_iter()
            .filter(|event| data(event, "still_active").is_null())
            .collect()
    }

    /// Pedidos de captura repetida para o endereço dado (P-02).
    fn captures(events: &[ClientEvent], browser: &str, ending: &str) -> usize {
        addressed(events, browser, ending)
            .into_iter()
            .filter(|event| data(event, "still_active") == true && is_alert(event))
            .count()
    }

    fn addressed<'a>(
        events: &'a [ClientEvent],
        browser: &str,
        ending: &str,
    ) -> Vec<&'a ClientEvent> {
        events
            .iter()
            .filter(|event| {
                kind(event) == "browser_url_changed"
                    && text(event, "browser") == Some(browser)
                    && text(event, "url")
                        .is_some_and(|address| synthetic(address) && address.ends_with(ending))
            })
            .collect()
    }

    /// Um alerta só, do item dado, para o endereço pedido.
    fn one_alert(events: &[ClientEvent], browser: &str, ending: &str, item: &str) -> bool {
        let found = pages(events, browser, ending);
        found.len() == 1
            && is_alert(found[0])
            && found[0].fields.blacklist_item.as_deref() == Some(item)
    }

    fn installed(executable: &str) -> bool {
        let relative = if executable == "chrome.exe" {
            r"Google\Chrome\Application"
        } else {
            r"Microsoft\Edge\Application"
        };
        ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .iter()
            .filter_map(std::env::var_os)
            .any(|root| Path::new(&root).join(relative).join(executable).is_file())
    }

    /// Roda um trecho de PowerShell e devolve o que ele escreveu.
    async fn powershell(script: &str) -> Option<String> {
        let wide: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let encoded = base64::engine::general_purpose::STANDARD.encode(wide);
        let output = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .await
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// Quanto do conteúdo da página aparece para um leitor de tela nas janelas do
    /// navegador aberto pelo provocador: (janelas, documentos, elementos dentro deles).
    /// Só olha navegador com o perfil temporário do provocador. A própria consulta faz
    /// o navegador ligar a acessibilidade da página; por isso vale a primeira resposta.
    async fn page_content(executable: &str) -> Option<(u32, u32, u32)> {
        let script = format!(
            r#"$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$AE = [System.Windows.Automation.AutomationElement]
$TS = [System.Windows.Automation.TreeScope]
$ids = @(Get-CimInstance Win32_Process -Filter "Name='{executable}'" | Where-Object {{ $_.CommandLine -like '*argos-provoker-*' -and $_.CommandLine -notlike '*--type=*' }} | ForEach-Object {{ [int]$_.ProcessId }})
$windows = 0; $documents = 0; $nodes = 0
foreach ($id in $ids) {{
    $own = New-Object System.Windows.Automation.AndCondition((New-Object System.Windows.Automation.PropertyCondition($AE::ProcessIdProperty, $id)), (New-Object System.Windows.Automation.PropertyCondition($AE::ClassNameProperty, 'Chrome_WidgetWin_1')))
    foreach ($window in $AE::RootElement.FindAll($TS::Children, $own)) {{
        $windows++
        $kind = New-Object System.Windows.Automation.PropertyCondition($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::Document)
        foreach ($document in $window.FindAll($TS::Descendants, $kind)) {{
            $documents++
            $nodes += $document.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition).Count
        }}
    }}
}}
"$windows $documents $nodes""#
        );
        let answer = powershell(&script).await?;
        let mut numbers = answer.split_whitespace().map(str::parse::<u32>);
        let found = (
            numbers.next()?.ok()?,
            numbers.next()?.ok()?,
            numbers.next()?.ok()?,
        );
        (found.0 > 0).then_some(found)
    }

    /// Coloca o cursor na barra de endereço da janela dada e escreve um endereço da
    /// blacklist sintética, sem navegar. Só é usado na janela aberta pelo provocador.
    async fn type_in_bar(handle: u64, typed: &str) -> bool {
        let script = format!(
            r"$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$AE = [System.Windows.Automation.AutomationElement]
$bar = $AE::FromHandle([IntPtr]{handle}).FindFirst([System.Windows.Automation.TreeScope]::Descendants, (New-Object System.Windows.Automation.PropertyCondition($AE::ClassNameProperty, 'OmniboxViewViews')))
$bar.SetFocus()
$bar.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('{typed}')
'ok'"
        );
        powershell(&script).await.as_deref() == Some("ok")
    }

    /// Janela aberta pelo provocador, como o coletor a lê, e quantas janelas de
    /// navegador a máquina tem.
    fn window_of(machine: &mut WindowsMachine, marker: &str) -> (Option<BrowserSeen>, usize) {
        // A lista de processos diz quais janelas são do Chrome e do Edge.
        let _ = machine.processes();
        let windows = machine.browsers().unwrap_or_default();
        let count = windows.len();
        let found = windows
            .into_iter()
            .find(|window| synthetic(&window.address) && window.address.contains(marker));
        (found, count)
    }

    /// Espera a janela do provocador aparecer na leitura do coletor.
    async fn wait_window(machine: &mut WindowsMachine, marker: &str) -> Option<BrowserSeen> {
        let end = Instant::now() + WINDOW_WAIT;
        while Instant::now() < end {
            if let (Some(window), _) = window_of(machine, marker) {
                return Some(window);
            }
            tokio::time::sleep(STEP).await;
        }
        None
    }

    /// Duração de cada varredura no intervalo dado, pela diferença dos contadores do laço.
    async fn scan_times(monitor: &Monitor, duration: Duration) -> Vec<Duration> {
        let mut times = Vec::new();
        let mut last = monitor.cost();
        let end = Instant::now() + duration;
        while Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(40)).await;
            if monitor.cost().scans == last.scans {
                continue;
            }
            // Os dois contadores não mudam no mesmo instante: relê depois de um momento.
            tokio::time::sleep(Duration::from_millis(10)).await;
            let now = monitor.cost();
            if now.scans == last.scans + 1 {
                times.push(now.total.saturating_sub(last.total));
            }
            last = now;
        }
        times
    }

    fn report_scans(label: &str, times: &[Duration]) {
        let count = u32::try_from(times.len().max(1)).unwrap_or(1);
        println!(
            "  {label}: {} varreduras; média {:?}; mais longa {:?}",
            times.len(),
            times.iter().sum::<Duration>() / count,
            times.iter().max().copied().unwrap_or_default()
        );
    }

    /// Tempo médio de uma leitura, em 20 repetições.
    fn timed(mut read: impl FnMut()) -> Duration {
        let started = Instant::now();
        for _ in 0..20 {
            read();
        }
        started.elapsed() / 20
    }

    /// Forma das leituras de integridade, extensões e dispositivos nesta máquina.
    async fn readings(machine: &mut WindowsMachine) {
        println!("\n== forma das leituras desta máquina (só contagens)");
        let integrity = machine.integrity();
        println!(
            "  depurador anexado: {:?}; sessão bloqueada: {:?}; relógio lido: {}; fuso lido: {}",
            integrity.debugger,
            integrity.locked,
            integrity.wall_ms.is_some(),
            integrity.time_zone.is_some()
        );
        let devices = machine.devices();
        println!(
            "  monitores ativos: {:?}; unidades removíveis ou externas: {:?}",
            devices.monitors,
            devices.drives.map(|drives| drives.len())
        );
        // Arquivo que o navegador está gravando é tentado de novo na leitura seguinte.
        let mut extensions = None;
        for _ in 0..5 {
            extensions = machine.extensions();
            if extensions.is_some() {
                break;
            }
            tokio::time::sleep(STEP).await;
        }
        match extensions {
            None => println!("  extensões: leitura não ficou pronta"),
            Some(extensions) => {
                let count = |wanted: Option<BrowserKind>| {
                    extensions
                        .iter()
                        .filter(|extension| match (extension.host, wanted) {
                            (ExtensionHost::Browser { browser, .. }, Some(wanted)) => {
                                browser == wanted
                            }
                            (ExtensionHost::VsCode, None) => true,
                            _ => false,
                        })
                        .count()
                };
                println!(
                    "  extensões habilitadas: Chrome {}, Edge {}; instaladas no VS Code: {}",
                    count(Some(BrowserKind::Chrome)),
                    count(Some(BrowserKind::Edge)),
                    count(None)
                );
            }
        }
        println!(
            "  custo médio de cada leitura: integridade {:?}; dispositivos {:?}; extensões sem mudança {:?}",
            timed(|| drop(machine.integrity())),
            timed(|| drop(machine.devices())),
            timed(|| drop(machine.extensions()))
        );
    }

    /// Controles da medição, antes de o cliente existir. Devolve os elementos de página
    /// vistos (a) com a acessibilidade da página ligada de propósito, para saber se a
    /// consulta do ensaio enxerga o conteúdo quando ele existe, e (b) em um navegador
    /// comum, para saber se outro programa desta máquina já a liga.
    async fn controls(
        provoker: &Path,
        name: &str,
        executable: &str,
    ) -> Outcome<(Option<u32>, Option<u32>)> {
        let nodes = |seen: Option<(u32, u32, u32)>| seen.map(|(_, _, nodes)| nodes);
        let mut scenario = background(
            provoker,
            &[
                "navegador",
                name,
                "exemplo.invalid/controle",
                "acessivel",
                "14",
            ],
        )?;
        tokio::time::sleep(Duration::from_secs(7)).await;
        let mut on = nodes(page_content(executable).await);
        if on == Some(0) {
            // A página pode ainda estar carregando.
            tokio::time::sleep(Duration::from_secs(2)).await;
            on = nodes(page_content(executable).await);
        }
        scenario.wait().await?;
        let mut scenario = background(
            provoker,
            &["navegador", name, "exemplo.invalid/controle", "12"],
        )?;
        tokio::time::sleep(Duration::from_secs(7)).await;
        let alone = nodes(page_content(executable).await);
        scenario.wait().await?;
        println!(
            "  {name}: elementos de página vistos com a acessibilidade ligada de propósito: {on:?}; em navegador comum, sem o cliente: {alone:?}"
        );
        Ok((on, alone))
    }

    /// Casos de endereço de um navegador, com o cliente já monitorando.
    async fn addresses(run: &mut Rehearsal, verdict: &mut Verdict, name: &str) -> Outcome<()> {
        let events = run
            .scenario(&["navegador", name, "child.synthetic.invalid/frente", "6"])
            .await?;
        verdict.check(
            &format!("{name}: página da blacklist gera um alerta com o endereço (CA-01, CT-040)"),
            one_alert(
                &events,
                name,
                "child.synthetic.invalid/frente",
                "Synthetic AI",
            ),
        );
        match pages(&events, name, "/frente").first() {
            Some(event) if data(event, "focused") == true => {
                println!("  janela em foco na leitura: o alerta já pede a captura");
            }
            _ => verdict.skip(
                &format!("{name}: pedido de captura com a janela em foco (P-02)"),
                "o Windows não deu o foco à janela aberta pelo ensaio",
            ),
        }

        let events = run
            .scenario(&["navegador", name, "exemplo.invalid/pagina", "6"])
            .await?;
        let found = pages(&events, name, "exemplo.invalid/pagina");
        verdict.check(
            &format!("{name}: página fora da blacklist gera registro com o endereço (CA-03)"),
            found.len() == 1 && !is_alert(found[0]),
        );

        let events = run
            .scenario(&[
                "navegador",
                name,
                "exemplo.invalid/busca?ir=/Synthetic-Term",
                "6",
            ])
            .await?;
        verdict.check(
            &format!(
                "{name}: termo da blacklist nos parâmetros de site liberado gera alerta (CA-04, CT-041)"
            ),
            one_alert(&events, name, "ir=/Synthetic-Term", "Synthetic Term"),
        );

        let what = format!(
            "{name}: endereço que aparece na janela de trás gera alerta, sem foco (CA-01, CT-082)"
        );
        let attempt = run
            .attempt(&[
                "navegador",
                name,
                "child.synthetic.invalid/atras",
                "atras",
                "6",
            ])
            .await?;
        match attempt {
            None => verdict.skip(
                &what,
                "o Windows não deixou a segunda janela ficar na frente",
            ),
            Some(events) => {
                let behind = pages(&events, name, "child.synthetic.invalid/atras");
                verdict.check(
                    &what,
                    one_alert(
                        &events,
                        name,
                        "child.synthetic.invalid/atras",
                        "Synthetic AI",
                    ) && data(behind[0], "focused").is_null(),
                );
                // A página de espera do provocador é um arquivo do computador; só a
                // forma é conferida.
                let local = events
                    .iter()
                    .filter(|event| {
                        kind(event) == "browser_url_changed"
                            && text(event, "browser") == Some(name)
                            && !is_alert(event)
                            && text(event, "url").is_some_and(|address| {
                                address.starts_with("file:///") && address.ends_with("/espera.html")
                            })
                    })
                    .count();
                verdict.check(
                    &format!(
                        "{name}: arquivo do computador aberto no navegador é registrado como file:///"
                    ),
                    local == 1,
                );
                // Ao fechar, a janela da frente pode sair primeiro e a de trás ganhar o foco.
                match captures(&events, name, "child.synthetic.invalid/atras") {
                    0 => println!(
                        "  a janela de trás não chegou a ganhar o foco: nenhum pedido de captura"
                    ),
                    count => verdict.check(
                        &format!(
                            "{name}: a janela de trás ganhou o foco e saiu um pedido de captura, em evento novo (P-02)"
                        ),
                        count == 1,
                    ),
                }
            }
        }

        let events = run
            .scenario(&[
                "navegador",
                name,
                "child.synthetic.invalid/anonima",
                "anonima",
                "6",
            ])
            .await?;
        verdict.check(
            &format!("{name}: página da blacklist em janela anônima gera alerta (CA-02, CT-042)"),
            one_alert(
                &events,
                name,
                "child.synthetic.invalid/anonima",
                "Synthetic AI",
            ),
        );
        Ok(())
    }

    /// Texto digitado na barra, sem navegar (CA-05).
    async fn typed_text(
        run: &mut Rehearsal,
        verdict: &mut Verdict,
        machine: &mut WindowsMachine,
        name: &str,
    ) -> Outcome<()> {
        let what = format!("{name}: texto digitado na barra não gera evento (CA-05)");
        let mut scenario = background(
            &run.provoker,
            &["navegador", name, "exemplo.invalid/digitando", "22"],
        )?;
        let window = wait_window(machine, "/digitando").await;
        // O cliente registra a página aberta antes de o ensaio mexer na barra.
        let mut events = run.fresh().await?;
        let mut editing = false;
        if let Some(window) = &window
            && type_in_bar(window.handle, "child.synthetic.invalid/digitado").await
        {
            // O que o coletor passa a ler nessa janela: o texto, marcado como edição.
            for _ in 0..10 {
                tokio::time::sleep(STEP).await;
                let _ = machine.processes();
                editing = machine.browsers().unwrap_or_default().iter().any(|seen| {
                    seen.handle == window.handle
                        && seen.editing
                        && seen.address.contains("/digitado")
                });
                if editing {
                    break;
                }
            }
        }
        // Dá ao cliente algumas varreduras com o texto na barra.
        tokio::time::sleep(Duration::from_secs(4)).await;
        scenario.wait().await?;
        events.extend(run.fresh().await?);
        summarize(
            &format!("navegador {name}: texto digitado na barra"),
            &events,
        );
        if editing {
            verdict.check(
                &what,
                addressed(&events, name, "/digitado").is_empty()
                    && pages(&events, name, "exemplo.invalid/digitando").len() == 1,
            );
        } else {
            verdict.skip(
                &what,
                "o ensaio não conseguiu deixar a barra em edição com o texto",
            );
        }
        Ok(())
    }

    pub async fn run() -> Outcome<()> {
        let provoker = provoker_path()?;
        let mut verdict = Verdict::default();
        let mut machine = WindowsMachine::default();
        readings(&mut machine).await;

        let browsers: Vec<(&str, &str)> = BROWSERS
            .iter()
            .copied()
            .filter(|(name, executable)| {
                let found = installed(executable);
                if !found {
                    println!("\n{name} não está instalado: casos desse navegador NÃO EXECUTADOS");
                }
                found
            })
            .collect();
        if browsers.is_empty() {
            return Err("nem o Chrome nem o Edge estão instalados".into());
        }

        println!("\n== acessibilidade da página: controles da medição, sem o cliente");
        let mut measured = Vec::new();
        for (name, executable) in &browsers {
            measured.push(controls(&provoker, name, executable).await?);
        }

        println!("\n== páginas abertas antes de o monitoramento começar");
        let mut open = Vec::new();
        for (name, _) in &browsers {
            let address = format!("child.synthetic.invalid/ja-aberta-{name}");
            open.push(background(&provoker, &["navegador", name, &address, "45"])?);
        }
        for (name, _) in &browsers {
            // A primeira leitura inclui a procura da barra; as seguintes, só a releitura.
            let started = Instant::now();
            let found = wait_window(&mut machine, &format!("/ja-aberta-{name}"))
                .await
                .is_some();
            println!(
                "  {name}: janela lida pelo coletor: {found} ({:?} desde o pedido)",
                started.elapsed()
            );
        }
        // Coletor novo, com as janelas já abertas: a primeira leitura inicia a thread do
        // navegador e procura a barra de cada janela; as seguintes só releem.
        let mut cold = WindowsMachine::default();
        let _ = cold.processes();
        let started = Instant::now();
        let first = cold.browsers();
        println!(
            "  coletor novo, primeira leitura (procura a barra): {:?}; respondeu dentro da espera: {}; janelas de navegador na máquina: {}",
            started.elapsed(),
            first.is_some(),
            first.map_or(0, |windows| windows.len())
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
        let mut rereads = Vec::new();
        for _ in 0..10 {
            let started = Instant::now();
            let _ = cold.browsers();
            rereads.push(started.elapsed());
            tokio::time::sleep(STEP).await;
        }
        println!(
            "  releituras pela referência guardada: média {:?}; mais longa {:?}",
            rereads.iter().sum::<Duration>() / 10,
            rereads.iter().max().copied().unwrap_or_default()
        );
        drop(cold);

        println!("\n#### Cliente monitorando, com a blacklist sintética");
        let mut run = Rehearsal::start(&provoker, true, summarize).await?;
        for (name, _) in &browsers {
            let found = pages(
                &run.baseline,
                name,
                &format!("child.synthetic.invalid/ja-aberta-{name}"),
            );
            verdict.check(
                &format!(
                    "{name}: página da blacklist já aberta gera alerta com already_open (CA-06)"
                ),
                found.len() == 1
                    && is_alert(found[0])
                    && data(found[0], "already_open") == true
                    && found[0].fields.blacklist_item.as_deref() == Some("Synthetic AI"),
            );
        }

        println!("\n== custo da varredura");
        let with_windows = scan_times(&run.monitor, MEASURE).await;
        report_scans("com as janelas do ensaio abertas", &with_windows);

        println!("\n== acessibilidade da página, depois de o cliente ler a janela");
        for ((name, executable), (on, alone)) in browsers.iter().zip(&measured) {
            let what = format!("{name}: a leitura do endereço não liga a acessibilidade da página");
            // Vale a primeira consulta: ela mesma faz o navegador ligar a acessibilidade.
            let seen = page_content(executable).await.map(|(_, _, nodes)| nodes);
            println!("  {name}: elementos de página vistos na janela que o cliente leu: {seen:?}");
            match (on, alone, seen) {
                (None, ..) | (_, None, _) | (.., None) => {
                    verdict.skip(&what, "a consulta à janela do provocador falhou");
                }
                (Some(0), ..) => verdict.skip(
                    &what,
                    "a consulta não enxergou o conteúdo da página nem com a acessibilidade ligada",
                ),
                (.., Some(0)) => verdict.check(&what, true),
                (_, Some(alone), _) if *alone > 0 => verdict.skip(
                    &what,
                    "nesta máquina o conteúdo da página já aparece sem o cliente",
                ),
                _ => verdict.check(&what, false),
            }
        }
        for mut scenario in open {
            scenario.wait().await?;
        }
        let closed = run.fresh().await?;
        summarize(
            "fechamento das janelas abertas antes do monitoramento",
            &closed,
        );
        verdict.check(
            "fechar a janela não gera evento de endereço do ensaio (RN-B)",
            closed.iter().all(|event| {
                // O evento de captura repetida não é mudança de endereço.
                !data(event, "still_active").is_null()
                    || text(event, "url").is_none_or(|address| !synthetic(address))
            }),
        );
        let without_windows = scan_times(&run.monitor, MEASURE).await;
        report_scans("sem as janelas do ensaio", &without_windows);

        for (name, _) in &browsers {
            println!("\n#### Endereço no {name}");
            addresses(&mut run, &mut verdict, name).await?;
            typed_text(&mut run, &mut verdict, &mut machine, name).await?;
        }

        println!("\n#### Depurador");
        let own = std::process::id().to_string();
        let events = run.scenario(&["depurador", &own, "4"]).await?;
        let attached: Vec<&ClientEvent> = events
            .iter()
            .filter(|event| kind(event) == "debugger_attached")
            .collect();
        verdict.check(
            "depurador anexado ao cliente gera um alerta, uma vez (CA-07, CT-051)",
            attached.len() == 1
                && is_alert(attached[0])
                && data(attached[0], "already_attached").is_null(),
        );
        let later = run.fresh().await?;
        summarize("depois de o depurador soltar", &later);
        verdict.check(
            "depois de solto, o alerta não se repete",
            later.iter().all(|event| kind(event) != "debugger_attached"),
        );

        let total = run.monitor.cost();
        println!(
            "\nNo ensaio todo: {} varreduras; mais longa {:?}",
            total.scans, total.longest
        );
        println!(
            "Resultado do ensaio: {}; não verificados: {}",
            if verdict.failed == 0 { "PASS" } else { "FAIL" },
            verdict.unverified
        );
        if verdict.failed == 0 {
            Ok(())
        } else {
            Err("um ou mais casos falharam".into())
        }
    }
}
