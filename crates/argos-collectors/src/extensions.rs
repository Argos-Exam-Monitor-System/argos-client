//! Extensões habilitadas no Chrome e no Edge e instaladas no VS Code (SPEC-009, 7.4).
//!
//! Só arquivos, sem nada do Windows. Do arquivo de preferências do navegador só a
//! lista de extensões é interpretada: histórico, cookies, senhas e favoritos não
//! são lidos. As pastas são parâmetro; nenhuma variável de ambiente as muda.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde::Deserialize;
use serde_json::Value;

use crate::{BrowserKind, ExtensionHost, ExtensionOrigin, ExtensionSeen};

/// Arquivos do perfil que podem trazer a lista de extensões.
const PREFERENCES: [&str; 2] = ["Secure Preferences", "Preferences"];
/// Teto do arquivo de preferências, que cresce com o uso do perfil.
const PREFERENCES_LIMIT: u64 = 32 << 20;
/// Teto compartilhado com o inventário inicial. Manifestos válidos de extensões
/// como o GitLens ultrapassam 1 MiB; a leitura continua limitada a 8 MiB.
pub(crate) const MANIFEST_LIMIT: u64 = 8 << 20;
/// Leituras seguidas sem sucesso de um arquivo nunca lido, antes de seguir sem ele.
const ATTEMPTS: u8 = 3;

/// Arquivo que existe e não pôde ser lido ou interpretado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unreadable;

/// Só o trecho do arquivo de preferências que interessa; o resto é pulado.
#[derive(Deserialize)]
struct Preferences {
    extensions: Option<Settings>,
}

#[derive(Deserialize)]
struct Settings {
    settings: Option<BTreeMap<String, Value>>,
}

/// Extensões habilitadas listadas em um arquivo de preferências. `None` quando o
/// conteúdo não é o esperado, como no meio de uma gravação.
fn enabled(bytes: &[u8], browser: BrowserKind) -> Option<Vec<ExtensionSeen>> {
    let preferences: Preferences = serde_json::from_slice(bytes).ok()?;
    let settings = preferences
        .extensions
        .and_then(|extensions| extensions.settings)
        .unwrap_or_default();
    Some(
        settings
            .iter()
            .filter_map(|(id, entry)| extension(id, entry, browser))
            .collect(),
    )
}

/// A entrada vira extensão habilitada quando tem origem conhecida, não é parte do
/// próprio navegador e não traz motivo de desativação (RN-E).
fn extension(id: &str, entry: &Value, browser: BrowserKind) -> Option<ExtensionSeen> {
    if id.len() != 32 || !id.bytes().all(|byte| (b'a'..=b'p').contains(&byte)) {
        return None;
    }
    let origin = match entry.get("location")?.as_i64()? {
        1 => ExtensionOrigin::Store,
        4 => ExtensionOrigin::Developer,
        8 => ExtensionOrigin::CommandLine,
        2 | 3 | 6 | 7 | 9 => ExtensionOrigin::External,
        // 5 e 10 são componentes embutidos no navegador.
        _ => return None,
    };
    // Lista nas versões atuais, número nas antigas; vazio ou zero é habilitada.
    let disabled = match entry.get("disable_reasons") {
        Some(Value::Array(reasons)) => !reasons.is_empty(),
        Some(Value::Number(reasons)) => reasons.as_i64() != Some(0),
        _ => false,
    };
    // Perfis antigos gravam o estado; só o 1 é "habilitada".
    let stopped = entry
        .get("state")
        .and_then(Value::as_i64)
        .is_some_and(|state| state != 1);
    if disabled || stopped {
        return None;
    }
    let manifest = entry.get("manifest");
    // O navegador não guarda o manifesto da extensão carregada de uma pasta.
    let text = |field: &str| {
        manifest
            .and_then(|manifest| manifest.get(field))
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    Some(ExtensionSeen {
        host: ExtensionHost::Browser { browser, origin },
        id: id.to_owned(),
        // `__MSG_nome__` é marcador de tradução, não o nome.
        name: text("name").filter(|name| !name.starts_with("__MSG_")),
        version: text("version"),
    })
}

/// Itens da pasta. Pasta que não existe é pasta vazia: o programa não está instalado.
fn children(folder: &Path) -> Result<Vec<fs::DirEntry>, Unreadable> {
    match fs::read_dir(folder) {
        Ok(entries) => entries
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| Unreadable),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(_) => Err(Unreadable),
    }
}

/// Arquivos de preferências de todos os perfis de um navegador, em ordem estável.
fn preference_files(root: &Path) -> Result<Vec<PathBuf>, Unreadable> {
    let mut files = Vec::new();
    for profile in children(root)? {
        for name in PREFERENCES {
            let file = profile.path().join(name);
            if file.is_file() {
                files.push(file);
            }
        }
    }
    files.sort();
    Ok(files)
}

fn load(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (u64::try_from(bytes.len()).ok()? <= limit).then_some(bytes)
}

/// Pastas de dados do Chrome e do Edge dentro de `%LOCALAPPDATA%`.
#[cfg(windows)]
pub(crate) fn browser_folders(local_appdata: &Path) -> Vec<(PathBuf, BrowserKind)> {
    vec![
        (
            local_appdata.join("Google/Chrome/User Data"),
            BrowserKind::Chrome,
        ),
        (
            local_appdata.join("Microsoft/Edge/User Data"),
            BrowserKind::Edge,
        ),
    ]
}

/// Pastas de extensões do VS Code e do VS Code Insiders na pasta do usuário.
#[cfg(windows)]
pub(crate) fn editor_folders(profile: &Path) -> Vec<PathBuf> {
    vec![
        profile.join(".vscode/extensions"),
        profile.join(".vscode-insiders/extensions"),
    ]
}

/// Extensões habilitadas em todos os perfis, uma vez por id. Leitura única, para o
/// inventário inicial: arquivo ilegível é falha, e não lista vazia.
#[cfg(any(windows, test))]
pub(crate) fn enabled_in(
    root: &Path,
    browser: BrowserKind,
) -> Result<Vec<ExtensionSeen>, Unreadable> {
    let mut found = BTreeMap::new();
    for file in preference_files(root)? {
        let bytes = load(&file, PREFERENCES_LIMIT).ok_or(Unreadable)?;
        for extension in enabled(&bytes, browser).ok_or(Unreadable)? {
            found.entry(extension.id.clone()).or_insert(extension);
        }
    }
    Ok(found.into_values().collect())
}

/// Data e tamanho: se mudarem, o arquivo é lido de novo.
type Stamp = (SystemTime, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let file = fs::metadata(path).ok()?;
    Some((file.modified().ok()?, file.len()))
}

#[derive(Default)]
struct PreferenceFile {
    /// `None` enquanto o arquivo não foi lido com sucesso nenhuma vez.
    stamp: Option<Stamp>,
    extensions: Vec<ExtensionSeen>,
    failures: u8,
}

/// Pasta de extensões do VS Code: uma subpasta por extensão.
struct EditorFolder {
    root: PathBuf,
    obsolete: Option<Stamp>,
    /// Subpastas que o VS Code marcou para apagar.
    removed: HashSet<String>,
    /// Extensão de cada subpasta já lida. O conteúdo não muda: versão nova é pasta nova.
    known: HashMap<String, ExtensionSeen>,
}

impl EditorFolder {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            obsolete: None,
            removed: HashSet::new(),
            known: HashMap::new(),
        }
    }

    fn read(&mut self) -> Vec<ExtensionSeen> {
        // Pasta ilegível nesta volta: fica o que já se sabia.
        let Ok(entries) = children(&self.root) else {
            return self.known.values().cloned().collect();
        };
        let marker = self.root.join(".obsolete");
        let current = stamp(&marker);
        if current != self.obsolete {
            match current {
                None => self.removed.clear(),
                Some(_) => match obsolete(&marker) {
                    Some(removed) => self.removed = removed,
                    // Em gravação: tenta de novo na próxima volta.
                    None => return self.known.values().cloned().collect(),
                },
            }
            self.obsolete = current;
        }
        let mut present = HashSet::new();
        for entry in entries {
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if self.removed.contains(&name) {
                continue;
            }
            // Subpasta ainda sem manifesto legível não entra e é tentada de novo.
            if !self.known.contains_key(&name)
                && let Some(extension) = editor_extension(&entry.path())
            {
                self.known.insert(name.clone(), extension);
            }
            present.insert(name);
        }
        self.known.retain(|name, _| present.contains(name));
        self.known.values().cloned().collect()
    }
}

/// Subpastas marcadas em `.obsolete`, que o VS Code apaga na próxima abertura.
fn obsolete(marker: &Path) -> Option<HashSet<String>> {
    let marked: BTreeMap<String, Value> =
        serde_json::from_slice(&load(marker, MANIFEST_LIMIT)?).ok()?;
    Some(
        marked
            .into_iter()
            .filter(|(_, value)| value.as_bool() == Some(true))
            .map(|(name, _)| name)
            .collect(),
    )
}

fn editor_extension(folder: &Path) -> Option<ExtensionSeen> {
    let manifest: Value =
        serde_json::from_slice(&load(&folder.join("package.json"), MANIFEST_LIMIT)?).ok()?;
    let text = |field: &str| {
        manifest
            .get(field)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    };
    Some(ExtensionSeen {
        host: ExtensionHost::VsCode,
        id: format!("{}.{}", text("publisher")?, text("name")?),
        // `%nome%` é marcador de tradução, não o nome.
        name: text("displayName")
            .filter(|name| !name.starts_with('%'))
            .map(str::to_owned),
        version: text("version").map(str::to_owned),
    })
}

/// Acompanha as extensões durante o monitoramento, relendo só o que mudou.
pub struct ExtensionWatcher {
    browsers: Vec<(PathBuf, BrowserKind)>,
    files: HashMap<PathBuf, PreferenceFile>,
    editors: Vec<EditorFolder>,
}

impl ExtensionWatcher {
    /// `browsers` são as pastas de dados de cada navegador, com um perfil por
    /// subpasta; `editors`, as pastas de extensões do VS Code.
    pub fn new(browsers: Vec<(PathBuf, BrowserKind)>, editors: Vec<PathBuf>) -> Self {
        Self {
            browsers,
            files: HashMap::new(),
            editors: editors.into_iter().map(EditorFolder::new).collect(),
        }
    }

    /// Extensões presentes agora. `None` enquanto algum arquivo de preferências
    /// ainda não pôde ser lido nenhuma vez: sem ele a lista de partida ficaria
    /// incompleta e a extensão antiga pareceria nova. Depois de lido, o arquivo
    /// que falha numa volta fica com a última leitura boa.
    pub fn read(&mut self) -> Option<Vec<ExtensionSeen>> {
        let mut waiting = false;
        let mut found = Vec::new();
        for (root, browser) in &self.browsers {
            let Ok(files) = preference_files(root) else {
                // Pasta ilegível nesta volta: fica o que já se sabia dos perfis dela.
                found.extend(
                    self.files
                        .iter()
                        .filter(|(path, _)| path.starts_with(root))
                        .flat_map(|(_, file)| file.extensions.iter().cloned()),
                );
                continue;
            };
            for path in &files {
                let file = self.files.entry(path.clone()).or_default();
                let current = stamp(path);
                if current.is_none() || current != file.stamp {
                    let read = current
                        .and_then(|_| load(path, PREFERENCES_LIMIT))
                        .and_then(|bytes| enabled(&bytes, *browser));
                    match read {
                        Some(extensions) => {
                            file.stamp = current;
                            file.extensions = extensions;
                            file.failures = 0;
                        }
                        None => {
                            file.failures = file.failures.saturating_add(1);
                            waiting |= file.stamp.is_none() && file.failures < ATTEMPTS;
                        }
                    }
                }
                found.extend(file.extensions.iter().cloned());
            }
            // Perfil apagado: as extensões dele saem.
            self.files
                .retain(|path, _| !path.starts_with(root) || files.contains(path));
        }
        for editor in &mut self.editors {
            found.extend(editor.read());
        }
        (!waiting).then_some(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STORE: &str = "aaaabbbbccccddddeeeeffffgggghhhh";
    const DEVELOPER: &str = "bbbbccccddddeeeeffffgggghhhhiiii";
    const DISABLED: &str = "ccccddddeeeeffffgggghhhhiiiijjjj";
    const COMPONENT: &str = "ddddeeeeffffgggghhhhiiiijjjjkkkk";

    /// Pasta só deste teste, apagada ao sair de escopo.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "argos-extensions-{name}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn write(&self, file: &str, content: &str) {
            let path = self.0.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn settings(entries: &[(&str, Value)]) -> String {
        let settings: serde_json::Map<String, Value> = entries
            .iter()
            .map(|(id, entry)| ((*id).to_owned(), entry.clone()))
            .collect();
        // O arquivo real traz muito mais; só a lista de extensões é interpretada.
        serde_json::json!({
            "extensions": {"settings": settings, "alerts": {"initialized": true}},
            "profile": {"name": "Synthetic"},
            "protection": {"macs": {}}
        })
        .to_string()
    }

    #[test]
    fn editor_watcher_reads_a_manifest_larger_than_one_mib() {
        let browser = Folder::new("large-manifest-browser");
        let editor = Folder::new("large-manifest-editor");
        let manifest = serde_json::json!({
            "publisher": "synthetic",
            "name": "large",
            "version": "1.0.0",
            "description": "x".repeat((1 << 20) + 64),
        })
        .to_string();
        editor.write("synthetic.large-1.0.0/package.json", &manifest);

        let found = watcher(&browser, &editor).read().unwrap();
        assert_eq!(ids(&found), ["synthetic.large"]);
    }

    fn store(name: &str) -> Value {
        serde_json::json!({"location": 1, "disable_reasons": [], "path": "id\\1.0_0",
                           "manifest": {"name": name, "version": "1.2.3"}})
    }

    fn ids(extensions: &[ExtensionSeen]) -> Vec<&str> {
        let mut ids: Vec<&str> = extensions
            .iter()
            .map(|extension| extension.id.as_str())
            .collect();
        ids.sort_unstable();
        ids
    }

    fn watcher(browser: &Folder, editor: &Folder) -> ExtensionWatcher {
        ExtensionWatcher::new(
            vec![(browser.0.clone(), BrowserKind::Chrome)],
            vec![editor.0.clone()],
        )
    }

    #[test]
    fn enabled_extension_is_the_one_without_a_disable_reason_that_is_not_built_in() {
        let content = settings(&[
            (STORE, store("Synthetic Store")),
            // Carregada de uma pasta: o navegador não guarda o manifesto.
            (
                DEVELOPER,
                serde_json::json!({"location": 4, "disable_reasons": [], "path": "C:\\pasta"}),
            ),
            (
                DISABLED,
                serde_json::json!({"location": 1, "disable_reasons": [1],
                                   "manifest": {"name": "Off", "version": "1.0"}}),
            ),
            (
                COMPONENT,
                serde_json::json!({"location": 5, "manifest": {"name": "Built in"}}),
            ),
            // Entradas que não são extensão instalada.
            (
                "eeeeffffgggghhhhiiiijjjjkkkkllll",
                serde_json::json!({"ack_external": true}),
            ),
            ("não é um id", store("Invalid")),
        ]);
        let found = enabled(content.as_bytes(), BrowserKind::Edge).unwrap();
        assert_eq!(ids(&found), [STORE, DEVELOPER]);
        let listed = found
            .iter()
            .find(|extension| extension.id == STORE)
            .unwrap();
        assert_eq!(
            listed.host,
            ExtensionHost::Browser {
                browser: BrowserKind::Edge,
                origin: ExtensionOrigin::Store
            }
        );
        assert_eq!(listed.name.as_deref(), Some("Synthetic Store"));
        assert_eq!(listed.version.as_deref(), Some("1.2.3"));
        let folder = found
            .iter()
            .find(|extension| extension.id == DEVELOPER)
            .unwrap();
        assert_eq!(
            folder.host,
            ExtensionHost::Browser {
                browser: BrowserKind::Edge,
                origin: ExtensionOrigin::Developer
            }
        );
        assert_eq!(
            (folder.name.as_deref(), folder.version.as_deref()),
            (None, None)
        );
    }

    #[test]
    fn old_profiles_and_other_origins_are_understood() {
        let content = settings(&[
            // Perfil antigo: motivo como número e estado gravado.
            (
                STORE,
                serde_json::json!({"location": 1, "disable_reasons": 0, "state": 1}),
            ),
            (DISABLED, serde_json::json!({"location": 1, "state": 0})),
            (
                COMPONENT,
                serde_json::json!({"location": 1, "disable_reasons": 8}),
            ),
            (
                DEVELOPER,
                serde_json::json!({"location": 8,
                                   "manifest": {"name": "__MSG_appName__", "version": "2"}}),
            ),
            (
                "ffffgggghhhhiiiijjjjkkkkllllmmmm",
                serde_json::json!({"location": 6}),
            ),
        ]);
        let found = enabled(content.as_bytes(), BrowserKind::Chrome).unwrap();
        let origin = |id: &str| {
            found
                .iter()
                .find(|extension| extension.id == id)
                .map(|extension| extension.host)
        };
        let chrome = |origin| {
            Some(ExtensionHost::Browser {
                browser: BrowserKind::Chrome,
                origin,
            })
        };
        assert_eq!(found.len(), 3);
        assert_eq!(origin(STORE), chrome(ExtensionOrigin::Store));
        assert_eq!(origin(DEVELOPER), chrome(ExtensionOrigin::CommandLine));
        assert_eq!(
            origin("ffffgggghhhhiiiijjjjkkkkllllmmmm"),
            chrome(ExtensionOrigin::External)
        );
        // O marcador de tradução não é o nome.
        let translated = found
            .iter()
            .find(|extension| extension.id == DEVELOPER)
            .unwrap();
        assert_eq!(translated.name, None);
        assert_eq!(translated.version.as_deref(), Some("2"));
    }

    #[test]
    fn file_without_the_list_is_empty_and_broken_file_is_unreadable() {
        assert_eq!(enabled(b"{}", BrowserKind::Chrome), Some(Vec::new()));
        assert_eq!(
            enabled(br#"{"extensions":{"alerts":{}}}"#, BrowserKind::Chrome),
            Some(Vec::new())
        );
        assert_eq!(enabled(b"", BrowserKind::Chrome), None);
        assert_eq!(
            enabled(br#"{"extensions":{"sett"#, BrowserKind::Chrome),
            None
        );
    }

    #[test]
    fn inventory_reads_every_profile_once_and_fails_on_a_broken_file() {
        let missing = std::env::temp_dir().join("argos-extensions-pasta-que-nao-existe");
        assert_eq!(enabled_in(&missing, BrowserKind::Chrome), Ok(Vec::new()));
        let browser = Folder::new("inventario");
        browser.write(
            "Default/Secure Preferences",
            &settings(&[(STORE, store("One"))]),
        );
        // Lista também em `Preferences`, como nos perfis antigos, e em outro perfil.
        browser.write(
            "Default/Preferences",
            &settings(&[(DEVELOPER, store("Two"))]),
        );
        browser.write(
            "Profile 1/Secure Preferences",
            &settings(&[(STORE, store("One")), (DISABLED, store("Three"))]),
        );
        // Pasta que não é perfil.
        browser.write("Crashpad/metadata", "synthetic");
        let found = enabled_in(&browser.0, BrowserKind::Chrome).unwrap();
        assert_eq!(ids(&found), [STORE, DEVELOPER, DISABLED]);
        browser.write("Profile 1/Secure Preferences", "{ em gravação");
        assert_eq!(enabled_in(&browser.0, BrowserKind::Chrome), Err(Unreadable));
    }

    #[test]
    fn watcher_reports_what_is_present_and_rereads_only_what_changed() {
        let browser = Folder::new("navegador");
        let editor = Folder::new("editor");
        browser.write(
            "Default/Secure Preferences",
            &settings(&[(STORE, store("One"))]),
        );
        let mut watcher = watcher(&browser, &editor);
        assert_eq!(ids(&watcher.read().unwrap()), [STORE]);
        // Extensão habilitada durante a sessão.
        browser.write(
            "Default/Secure Preferences",
            &settings(&[(STORE, store("One")), (DEVELOPER, store("Two"))]),
        );
        assert_eq!(ids(&watcher.read().unwrap()), [STORE, DEVELOPER]);
        // Arquivo em gravação: fica a última leitura boa, sem dar extensão por removida.
        browser.write(
            "Default/Secure Preferences",
            "{ em gravação, bem maior que antes",
        );
        assert_eq!(ids(&watcher.read().unwrap()), [STORE, DEVELOPER]);
        browser.write(
            "Default/Secure Preferences",
            &settings(&[(DEVELOPER, store("Two"))]),
        );
        assert_eq!(ids(&watcher.read().unwrap()), [DEVELOPER]);
        // Perfil apagado: as extensões dele saem.
        fs::remove_dir_all(browser.0.join("Default")).unwrap();
        assert!(watcher.read().unwrap().is_empty());
    }

    #[test]
    fn file_never_read_holds_the_first_list_for_a_few_attempts() {
        let browser = Folder::new("partida");
        let editor = Folder::new("partida-editor");
        browser.write("Default/Secure Preferences", "{ em gravação");
        let mut watcher = watcher(&browser, &editor);
        for _ in 1..ATTEMPTS {
            assert_eq!(watcher.read(), None);
        }
        // Arquivo que não se recupera não segura o monitoramento para sempre.
        assert_eq!(watcher.read(), Some(Vec::new()));
        browser.write(
            "Default/Secure Preferences",
            &settings(&[(STORE, store("One"))]),
        );
        assert_eq!(ids(&watcher.read().unwrap()), [STORE]);
    }

    #[test]
    fn vscode_extensions_are_the_installed_ones_minus_the_obsolete() {
        let browser = Folder::new("sem-navegador");
        let editor = Folder::new("vscode");
        editor.write(
            "synthetic.assistant-1.0.0/package.json",
            r#"{"publisher":"Synthetic","name":"assistant","displayName":"Assistant","version":"1.0.0"}"#,
        );
        editor.write(
            "synthetic.theme-2.0.0/package.json",
            r#"{"publisher":"synthetic","name":"theme","displayName":"%displayName%","version":"2.0.0"}"#,
        );
        editor.write("extensions.json", "[]");
        let mut watcher = watcher(&browser, &editor);
        let found = watcher.read().unwrap();
        assert_eq!(ids(&found), ["Synthetic.assistant", "synthetic.theme"]);
        let assistant = found
            .iter()
            .find(|extension| extension.id == "Synthetic.assistant")
            .unwrap();
        assert_eq!(assistant.host, ExtensionHost::VsCode);
        assert_eq!(assistant.name.as_deref(), Some("Assistant"));
        assert_eq!(assistant.version.as_deref(), Some("1.0.0"));
        let theme = found
            .iter()
            .find(|extension| extension.id == "synthetic.theme")
            .unwrap();
        assert_eq!(theme.name, None);
        // Instalação em andamento: a pasta sem manifesto não entra e é tentada de novo.
        fs::create_dir_all(editor.0.join("synthetic.new-0.1.0")).unwrap();
        assert_eq!(watcher.read().unwrap().len(), 2);
        editor.write(
            "synthetic.new-0.1.0/package.json",
            r#"{"publisher":"synthetic","name":"new","version":"0.1.0"}"#,
        );
        assert_eq!(watcher.read().unwrap().len(), 3);
        // Desinstalada: o VS Code marca a pasta e só a apaga depois.
        editor.write(".obsolete", r#"{"synthetic.theme-2.0.0":true}"#);
        assert_eq!(
            ids(&watcher.read().unwrap()),
            ["Synthetic.assistant", "synthetic.new"]
        );
        fs::remove_file(editor.0.join(".obsolete")).unwrap();
        assert_eq!(watcher.read().unwrap().len(), 3);
    }
}
