//! Inventário pontual após aceite. Das extensões lê só a lista do perfil do navegador e
//! os manifestos do VS Code, não histórico nem cookies.
use crate::CollectError;
use crate::extensions::MANIFEST_LIMIT;
use argos_common::{BrowserExtension, EditorExtension, InitialState};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputerSnapshot {
    pub computer_id_hash: String,
    pub hostname: String,
    pub windows_user: String,
    pub os: String,
    pub initial_state: InitialState,
}
pub trait InitialSnapshotProvider: Send + Sync {
    fn capture(&self) -> Result<ComputerSnapshot, CollectError>;
}

fn failure() -> CollectError {
    CollectError("não foi possível obter o inventário inicial completo; tente novamente".into())
}
fn sanitize_url(raw: &str) -> Result<String, CollectError> {
    let mut url = url::Url::parse(raw).map_err(|_| failure())?;
    if !url.username().is_empty() {
        url.set_username("").map_err(|_| failure())?;
    }
    if url.password().is_some() {
        url.set_password(None).map_err(|_| failure())?;
    }
    url.set_query(None);
    url.set_fragment(None);
    Ok(url.into())
}
fn sanitize_proxy(proxy: &mut argos_common::ProxyInfo) -> Result<(), CollectError> {
    proxy.auto_config_url = proxy
        .auto_config_url
        .as_deref()
        .filter(|v| !v.is_empty())
        .map(sanitize_url)
        .transpose()?;
    if let Some(raw) = proxy.server.as_deref().filter(|v| !v.is_empty()) {
        let mut addresses = Vec::new();
        for part in raw.split(';') {
            let (prefix, address) = match part.split_once('=') {
                Some((scheme, address)) if ["http", "https", "ftp", "socks"].contains(&scheme) => {
                    (format!("{scheme}="), address)
                }
                _ => (String::new(), part),
            };
            let cleaned = if address.contains("://") {
                sanitize_url(address)?
            } else {
                let address = address.rsplit('@').next().ok_or_else(failure)?;
                let address = address.split(['?', '#']).next().ok_or_else(failure)?;
                // Validar também o endereço sem esquema antes de registrá-lo.
                let url = url::Url::parse(&format!("http://{address}")).map_err(|_| failure())?;
                if url.host_str().is_none() {
                    return Err(failure());
                }
                address.into()
            };
            addresses.push(format!("{prefix}{cleaned}"));
        }
        proxy.server = Some(addresses.join(";"));
    }
    Ok(())
}
fn children(path: &Path) -> Result<Vec<PathBuf>, CollectError> {
    match fs::read_dir(path) {
        Ok(entries) => entries
            .map(|entry| entry.map(|v| v.path()).map_err(|_| failure()))
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(_) => Err(failure()),
    }
}
fn metadata(path: &Path, root: &Path) -> Result<Value, CollectError> {
    let actual = path.canonicalize().map_err(|_| failure())?;
    let root = root.canonicalize().map_err(|_| failure())?;
    if !actual.starts_with(root) {
        return Err(failure());
    }
    let file = fs::File::open(actual).map_err(|_| failure())?;
    use std::io::Read;
    let mut bytes = Vec::new();
    file.take(MANIFEST_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| failure())?;
    if bytes.len() as u64 > MANIFEST_LIMIT {
        return Err(failure());
    }
    serde_json::from_slice(&bytes).map_err(|_| failure())
}
fn editor_extensions(root: &Path) -> Result<Vec<EditorExtension>, CollectError> {
    let obsolete_path = root.join(".obsolete");
    let obsolete = if obsolete_path.try_exists().map_err(|_| failure())? {
        metadata(&obsolete_path, root)?
    } else {
        Value::Null
    };
    let mut result = BTreeMap::new();
    for path in children(root)? {
        if !fs::metadata(&path).map_err(|_| failure())?.is_dir() {
            continue;
        }
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(failure)?;
        if obsolete.get(filename).and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let manifest = metadata(&path.join("package.json"), root)?;
        let publisher = manifest
            .get("publisher")
            .and_then(Value::as_str)
            .ok_or_else(failure)?;
        let name = manifest
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(failure)?;
        let id = format!("{publisher}.{name}");
        result.insert(
            id.clone(),
            EditorExtension {
                id,
                name: manifest
                    .get("displayName")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            },
        );
    }
    Ok(result.into_values().collect())
}

#[cfg(windows)]
pub struct WindowsSnapshot;

#[cfg(windows)]
impl InitialSnapshotProvider for WindowsSnapshot {
    fn capture(&self) -> Result<ComputerSnapshot, CollectError> {
        use crate::{ProcessCollector, WindowsProcesses};
        use sha2::{Digest, Sha256};
        let mut raw = crate::win_snapshot::read()?;
        sanitize_proxy(&mut raw.proxy)?;
        if raw.machine_guid.trim().is_empty()
            || raw.hostname.is_empty()
            || raw.windows_user.is_empty()
            || raw.os.chars().count() > 50
        {
            return Err(failure());
        }
        // Extensões habilitadas, pela mesma leitura que o monitoramento usa (SPEC-009, P-07).
        let mut browser_extensions = Vec::new();
        for (root, browser) in crate::extensions::browser_folders(&raw.local_appdata) {
            let enabled = crate::extensions::enabled_in(&root, browser).map_err(|_| failure())?;
            browser_extensions.extend(enabled.into_iter().map(|extension| BrowserExtension {
                browser: browser.as_str().into(),
                id: extension.id,
                name: extension.name,
            }));
        }
        let mut vscode_extensions = editor_extensions(&raw.profile.join(".vscode/extensions"))?;
        vscode_extensions.extend(editor_extensions(
            &raw.profile.join(".vscode-insiders/extensions"),
        )?);
        let programs = WindowsProcesses
            .list()?
            .into_iter()
            .filter(|p| !p.name.is_empty())
            .map(|p| argos_common::ProgramInfo {
                name: p.name,
                path: None,
                original_name: None,
                signer: None,
            })
            .collect();
        Ok(ComputerSnapshot {
            computer_id_hash: hex::encode(Sha256::digest(
                raw.machine_guid.trim().to_lowercase().as_bytes(),
            )),
            hostname: raw.hostname,
            windows_user: raw.windows_user,
            os: raw.os,
            initial_state: InitialState {
                programs,
                browser_extensions,
                vscode_extensions,
                monitors: raw.monitors,
                network: raw.network,
                proxy: raw.proxy,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("argos-inventory-{}-{nanos}", std::process::id()));
            fs::create_dir_all(path.join("synthetic.large-1.0.0")).unwrap();
            Self(path)
        }

        fn write(&self, bytes: &[u8]) {
            fs::write(self.0.join("synthetic.large-1.0.0/package.json"), bytes).unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn editor_inventory_accepts_a_manifest_at_the_shared_limit() {
        let folder = Folder::new();
        let mut manifest =
            br#"{"publisher":"synthetic","name":"large","displayName":"Synthetic Large"}"#.to_vec();
        manifest.resize(MANIFEST_LIMIT as usize, b' ');
        folder.write(&manifest);

        let found = editor_extensions(&folder.0).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "synthetic.large");
        assert_eq!(found[0].name.as_deref(), Some("Synthetic Large"));
    }

    #[test]
    fn editor_inventory_rejects_a_manifest_above_the_shared_limit() {
        let folder = Folder::new();
        let mut manifest = br#"{"publisher":"synthetic","name":"large"}"#.to_vec();
        manifest.resize(MANIFEST_LIMIT as usize + 1, b' ');
        folder.write(&manifest);

        assert!(editor_extensions(&folder.0).is_err());
    }

    #[test]
    fn editor_inventory_still_rejects_invalid_json() {
        let folder = Folder::new();
        folder.write(br#"{"publisher":"synthetic","name":"large""#);

        assert!(editor_extensions(&folder.0).is_err());
    }

    /// Diagnóstico solicitado pelo operador: sem saída do inventário nem envio à API.
    #[cfg(windows)]
    #[test]
    #[ignore = "lê o inventário real; executar somente sob solicitação do operador"]
    fn this_machine_yields_a_complete_inventory() {
        let snapshot = WindowsSnapshot.capture().unwrap();
        assert!(!snapshot.computer_id_hash.is_empty());
        assert!(!snapshot.hostname.is_empty());
        assert!(!snapshot.windows_user.is_empty());
    }

    #[test]
    fn proxy_inventory_never_forwards_embedded_credentials_or_url_tokens() {
        let mut proxy = argos_common::ProxyInfo {
            enabled: true,
            server: Some("http=alice:private@proxy.invalid:3128;https=proxy.invalid:443".into()),
            auto_config_url: Some(
                "https://user:private@proxy.invalid/config.pac?token=private#private".into(),
            ),
        };
        sanitize_proxy(&mut proxy).unwrap();
        let encoded = serde_json::to_string(&proxy).unwrap();
        assert!(!encoded.contains("private"));
        assert!(!encoded.contains("alice"));
        assert_eq!(
            proxy.auto_config_url.as_deref(),
            Some("https://proxy.invalid/config.pac")
        );
    }
}
