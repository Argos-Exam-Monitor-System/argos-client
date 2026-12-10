//! Modos de coleta ligados ao agente (SPEC-007 e SPEC-009).
//!
//! Uma thread própria lê a máquina a cada varredura e a cada aviso de troca de
//! foco. As regras dizem o que virou evento e o agente grava na fila. Fora do
//! monitoramento autorizado a máquina não é lida.
//!
//! Linha de comando, título de janela, endereço do navegador e o print da tela
//! seguem só para a fila: nada daqui vai para log ou para a saída do cliente.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use argos_collectors::{
    BrowserKind, BrowserSeen, ConcealedWindow, DesktopSeen, DevicesSeen, DriveBusSeen, DriveSeen,
    ExtensionHost, ExtensionOrigin, ExtensionSeen, IntegritySeen, Machine, ProcessFacts,
    ProcessSeen, Screenshot, WindowSeen,
};
use argos_common::{Observation, VerifiedBlacklist};
use argos_rules::{
    Browser, BrowserWindow, Desktop, Devices, Drive, DriveBus, DriveKind, Extension,
    ExtensionPlace, ExtensionSource, Finding, FocusedWindow, HiddenWindow, Integrity, Modes,
    ProcessDetails, ProcessEntry, Readings, TimeZone,
};
use tokio::runtime::Handle;
use uuid::Uuid;

use crate::agent::Agent;

/// Intervalo entre varreduras (SPEC-007, P-01).
pub const SCAN_INTERVAL: Duration = Duration::from_secs(1);

/// As extensões são conferidas a cada tantas varreduras: 5 segundos no intervalo
/// padrão (SPEC-009, 7.1). Elas mudam pouco e a conferência olha arquivos.
pub const EXTENSIONS_EVERY: u64 = 5;

enum Signal {
    Focus,
    Stop,
}

/// Custo das varreduras, para conferir que o intervalo de 1 segundo não pesa. O
/// print é contado à parte (SPEC-013, 7.2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScanCost {
    pub scans: u64,
    pub total: Duration,
    pub longest: Duration,
    pub captures: u64,
    pub longest_capture: Duration,
}

#[derive(Default)]
struct Counters {
    scans: AtomicU64,
    total_micros: AtomicU64,
    longest_micros: AtomicU64,
    captures: AtomicU64,
    longest_capture_micros: AtomicU64,
}

fn micros(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX)
}

impl Counters {
    fn add(&self, elapsed: Duration) {
        let micros = micros(elapsed);
        self.scans.fetch_add(1, Ordering::Relaxed);
        self.total_micros.fetch_add(micros, Ordering::Relaxed);
        self.longest_micros.fetch_max(micros, Ordering::Relaxed);
    }

    fn add_capture(&self, elapsed: Duration) {
        self.captures.fetch_add(1, Ordering::Relaxed);
        self.longest_capture_micros
            .fetch_max(micros(elapsed), Ordering::Relaxed);
    }
}

/// Mantém os modos de coleta rodando. Para ao sair de escopo.
pub struct Monitor {
    signals: SyncSender<Signal>,
    counters: Arc<Counters>,
    thread: Option<JoinHandle<()>>,
}

impl Monitor {
    /// `runtime` é o do agente: a thread do monitor espera nele cada gravação.
    pub fn start(
        agent: Arc<Agent>,
        runtime: Handle,
        machine: impl Machine + 'static,
        interval: Duration,
    ) -> std::io::Result<Self> {
        // Um lugar só: avisos de foco que chegam juntos viram uma leitura.
        let (signals, received) = mpsc::sync_channel(1);
        let counters = Arc::new(Counters::default());
        let shared = Arc::clone(&counters);
        let thread = std::thread::Builder::new()
            .name("argos-monitor".into())
            .spawn(move || run(&agent, &runtime, machine, &received, interval, &shared))?;
        Ok(Self {
            signals,
            counters,
            thread: Some(thread),
        })
    }

    /// Para quem recebe o aviso do sistema: a chamada pede a leitura da janela em
    /// foco e nunca espera. Com um pedido já pendente, o novo é dispensado.
    pub fn focus_notifier(&self) -> impl Fn() + Send + 'static {
        let signals = self.signals.clone();
        move || {
            let _ = signals.try_send(Signal::Focus);
        }
    }

    pub fn cost(&self) -> ScanCost {
        ScanCost {
            scans: self.counters.scans.load(Ordering::Relaxed),
            total: Duration::from_micros(self.counters.total_micros.load(Ordering::Relaxed)),
            longest: Duration::from_micros(self.counters.longest_micros.load(Ordering::Relaxed)),
            captures: self.counters.captures.load(Ordering::Relaxed),
            longest_capture: Duration::from_micros(
                self.counters.longest_capture_micros.load(Ordering::Relaxed),
            ),
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.signals.send(Signal::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Estado de uma conexão autorizada. Conexão nova começa do zero, com nova
/// leitura do que já está aberto.
struct Watch {
    connection_id: Uuid,
    modes: Modes,
    blacklist: Option<VerifiedBlacklist>,
    version: Option<i32>,
    /// Varreduras que faltam para conferir as extensões de novo.
    extensions_in: u64,
}

fn run(
    agent: &Agent,
    runtime: &Handle,
    mut machine: impl Machine,
    signals: &Receiver<Signal>,
    interval: Duration,
    counters: &Counters,
) {
    let clock = Instant::now();
    let mut watch: Option<Watch> = None;
    let mut next = Instant::now();
    // Prova em andamento: o atualizador não instala enquanto o sinal existir (SPEC-015, P-22).
    let mut flag = crate::monitoring_flag::MonitoringFlag::new();
    loop {
        let scan = match signals.recv_timeout(next.saturating_duration_since(Instant::now())) {
            // A varredura vencida passa na frente: ela também lê a janela em foco, e
            // assim uma sequência de avisos não deixa os processos sem leitura.
            Ok(Signal::Focus) => Instant::now() >= next,
            Err(RecvTimeoutError::Timeout) => true,
            Ok(Signal::Stop) | Err(RecvTimeoutError::Disconnected) => return,
        };
        if scan {
            next = Instant::now() + interval;
        }
        // Aviso de foco fora do monitoramento: nada a ler.
        if !scan && watch.is_none() {
            continue;
        }
        let Some(monitoring) = runtime.block_on(agent.monitoring()) else {
            watch = None;
            flag.set(false);
            continue;
        };
        flag.set(true);
        if watch
            .as_ref()
            .is_some_and(|watch| watch.connection_id != monitoring.connection_id)
        {
            watch = None;
        }
        if !scan && watch.is_none() {
            continue;
        }
        let current = watch.get_or_insert_with(|| Watch {
            connection_id: monitoring.connection_id,
            modes: Modes::new(),
            blacklist: None,
            version: None,
            extensions_in: 0,
        });
        if current.version != Some(monitoring.blacklist_version) {
            current.blacklist = runtime.block_on(agent.blacklist());
            current.version = Some(
                current
                    .blacklist
                    .as_ref()
                    .map_or(0, VerifiedBlacklist::version),
            );
        }
        let now_ms = u64::try_from(clock.elapsed().as_millis()).unwrap_or(u64::MAX);
        let findings = if scan {
            let started = Instant::now();
            let findings = sweep(&mut machine, current, now_ms);
            counters.add(started.elapsed());
            findings
        } else {
            current
                .modes
                .focus_changed(machine.focused().map(focused), now_ms)
        };
        // Uma captura por volta, dividida entre os alertas que pedem print: cada um
        // ganha a própria evidência com a mesma imagem (SPEC-013, P-08).
        let mut shot: Option<Option<Screenshot>> = None;
        for finding in findings {
            let print = if finding.capture {
                shot.get_or_insert_with(|| {
                    let started = Instant::now();
                    let taken = machine.capture();
                    counters.add_capture(started.elapsed());
                    taken
                })
                .as_ref()
            } else {
                None
            };
            let observation = Observation::new(finding.event_type, finding.data);
            let recorded = runtime.block_on(
                agent.record_with_print(observation, print.map(|shot| shot.jpeg.as_slice())),
            );
            if recorded.is_err() {
                // Autorização encerrada ou fila indisponível: para e recomeça do
                // zero quando o monitoramento voltar.
                watch = None;
                break;
            }
        }
    }
}

/// Uma varredura: processos, dados dos processos novos, janelas, navegador,
/// integridade, extensões e dispositivos.
fn sweep(machine: &mut impl Machine, watch: &mut Watch, now_ms: u64) -> Vec<Finding> {
    // Lista ilegível nesta volta: tenta na próxima, sem dar processo por encerrado.
    let Ok(seen) = machine.processes() else {
        return Vec::new();
    };
    let processes: Vec<ProcessEntry> = seen.into_iter().map(entry).collect();
    let unknown = watch.modes.unknown(&processes);
    let asked: Vec<ProcessSeen> = unknown.iter().map(seen_again).collect();
    let details = unknown
        .iter()
        .map(ProcessEntry::key)
        .zip(machine.facts(&asked).into_iter().map(details))
        .collect();
    let desktop = desktop(machine.desktop());
    // Depois dos processos: o coletor reconhece por eles as janelas de navegador.
    let browsers = machine
        .browsers()
        .map(|windows| windows.into_iter().map(browser_window).collect());
    let integrity = integrity(machine.integrity());
    let extensions = if watch.extensions_in == 0 {
        machine
            .extensions()
            .map(|extensions| extensions.into_iter().map(extension).collect())
    } else {
        None
    };
    // Leitura que ainda não ficou pronta é tentada de novo na varredura seguinte.
    watch.extensions_in = match (&extensions, watch.extensions_in) {
        (Some(_), _) => EXTENSIONS_EVERY - 1,
        (None, 0) => 0,
        (None, left) => left - 1,
    };
    let devices = devices(machine.devices());
    watch.modes.scan(
        Readings {
            processes,
            details,
            desktop,
            browsers,
            integrity: Some(integrity),
            extensions,
            devices: Some(devices),
        },
        watch.blacklist.as_ref(),
        now_ms,
    )
}

// Coletores e regras não se conhecem: o cliente leva os dados de um para o outro.

fn entry(process: ProcessSeen) -> ProcessEntry {
    ProcessEntry {
        pid: process.pid,
        parent_pid: process.parent_pid,
        name: process.name,
        started_at: process.started_at,
    }
}

fn seen_again(process: &ProcessEntry) -> ProcessSeen {
    ProcessSeen {
        pid: process.pid,
        parent_pid: process.parent_pid,
        name: process.name.clone(),
        started_at: process.started_at,
    }
}

fn details(facts: ProcessFacts) -> ProcessDetails {
    ProcessDetails {
        path: facts.path,
        command_line: facts.command_line,
        original_name: facts.original_name,
        // A assinatura não é lida nesta entrega (SPEC-007, D-06). As regras seguem
        // prontas para o campo, que a API também compara.
        signer: None,
        console: facts.console,
    }
}

fn focused(window: WindowSeen) -> FocusedWindow {
    FocusedWindow {
        handle: window.handle,
        pid: window.pid,
        process_name: window.process_name,
        title: window.title,
    }
}

fn hidden(window: ConcealedWindow) -> HiddenWindow {
    HiddenWindow {
        handle: window.handle,
        pid: window.pid,
        process_name: window.process_name,
        path: window.path,
        signer: None,
        title: window.title,
        x: window.x,
        y: window.y,
        width: window.width,
        height: window.height,
        affinity: window.affinity,
    }
}

fn desktop(seen: DesktopSeen) -> Desktop {
    Desktop {
        focused: seen.focused.map(focused),
        hidden: seen.concealed.into_iter().map(hidden).collect(),
        window_pids: seen.window_pids,
        shell_pid: seen.shell_pid,
    }
}

fn browser(kind: BrowserKind) -> Browser {
    match kind {
        BrowserKind::Chrome => Browser::Chrome,
        BrowserKind::Edge => Browser::Edge,
    }
}

fn browser_window(window: BrowserSeen) -> BrowserWindow {
    BrowserWindow {
        handle: window.handle,
        pid: window.pid,
        browser: browser(window.browser),
        address: window.address,
        editing: window.editing,
    }
}

fn integrity(seen: IntegritySeen) -> Integrity {
    Integrity {
        debugger: seen.debugger,
        locked: seen.locked,
        wall_ms: seen.wall_ms,
        time_zone: seen.time_zone.map(|zone| TimeZone {
            id: zone.id,
            offset_minutes: zone.offset_minutes,
        }),
    }
}

fn extension(seen: ExtensionSeen) -> Extension {
    let place = match seen.host {
        ExtensionHost::Browser {
            browser: kind,
            origin,
        } => ExtensionPlace::Browser {
            browser: browser(kind),
            source: match origin {
                ExtensionOrigin::Store => ExtensionSource::Store,
                ExtensionOrigin::Developer => ExtensionSource::Developer,
                ExtensionOrigin::CommandLine => ExtensionSource::CommandLine,
                ExtensionOrigin::External => ExtensionSource::External,
            },
        },
        ExtensionHost::VsCode => ExtensionPlace::VsCode,
    };
    Extension {
        place,
        id: seen.id,
        name: seen.name,
        version: seen.version,
    }
}

fn drive(seen: DriveSeen) -> Drive {
    Drive {
        letter: seen.letter,
        kind: if seen.removable {
            DriveKind::Removable
        } else {
            DriveKind::External
        },
        bus: match seen.bus {
            DriveBusSeen::Usb => DriveBus::Usb,
            DriveBusSeen::Sd => DriveBus::Sd,
            DriveBusSeen::Other => DriveBus::Other,
        },
    }
}

fn devices(seen: DevicesSeen) -> Devices {
    Devices {
        monitors: seen.monitors,
        drives: seen
            .drives
            .map(|drives| drives.into_iter().map(drive).collect()),
    }
}
