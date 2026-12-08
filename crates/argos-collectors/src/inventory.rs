//! Inventário pontual após aceite. Lê somente manifests de extensões, não histórico/cookies.
use crate::CollectError;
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
    file.take(1_048_577)
        .read_to_end(&mut bytes)
        .map_err(|_| failure())?;
    if bytes.len() > 1_048_576 {
        return Err(failure());
    }
    serde_json::from_slice(&bytes).map_err(|_| failure())
}
fn chrome_extensions(root: &Path, browser: &str) -> Result<Vec<BrowserExtension>, CollectError> {
    let mut result = BTreeMap::new();
    for profile in children(root)? {
        if !fs::metadata(&profile).map_err(|_| failure())?.is_dir() {
            continue;
        }
        for id_dir in children(&profile.join("Extensions"))? {
            if !fs::metadata(&id_dir).map_err(|_| failure())?.is_dir() {
                continue;
            }
            let id = id_dir
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(failure)?;
            if id.len() != 32 || !id.bytes().all(|b| (b'a'..=b'p').contains(&b)) {
                continue;
            }
            let mut versions = Vec::new();
            for version in children(&id_dir)? {
                if !fs::metadata(&version).map_err(|_| failure())?.is_dir() {
                    continue;
                }
                let manifest = metadata(&version.join("manifest.json"), root)?;
                let number = manifest
                    .get("version")
                    .and_then(Value::as_str)
                    .ok_or_else(failure)?;
                let number = number
                    .split('.')
                    .map(str::parse::<u32>)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| failure())?;
                versions.push((
                    number,
                    manifest
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                ));
            }
            versions.sort_by(|a, b| a.0.cmp(&b.0));
            if let Some((_, name)) = versions.pop() {
                result.insert(
                    id.to_owned(),
                    BrowserExtension {
                        browser: browser.into(),
                        id: id.into(),
                        name,
                    },
                );
            }
        }
    }
    Ok(result.into_values().collect())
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
        let mut browser_extensions =
            chrome_extensions(&raw.local_appdata.join("Google/Chrome/User Data"), "chrome")?;
        browser_extensions.extend(chrome_extensions(
            &raw.local_appdata.join("Microsoft/Edge/User Data"),
            "edge",
        )?);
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
    #[test]
    fn inventory_does_not_confuse_missing_installation_and_corrupt_manifest() {
        let root = std::env::temp_dir().join(format!("argos-snapshot-{}", std::process::id()));
        // Diretório único da fixture; não apagar árvores existentes.
        let root = root.join(format!(
            "{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        assert!(chrome_extensions(&root, "chrome").unwrap().is_empty());
        let extension = root.join("Default/Extensions/aaaabbbbccccddddeeeeffffgggghhhh/1.0");
        fs::create_dir_all(&extension).unwrap();
        fs::write(
            extension.join("manifest.json"),
            r#"{"name":"Synthetic","version":"1.0"}"#,
        )
        .unwrap();
        assert_eq!(
            chrome_extensions(&root, "chrome").unwrap()[0].id,
            "aaaabbbbccccddddeeeeffffgggghhhh"
        );
        fs::write(extension.join("manifest.json"), "invalid").unwrap();
        assert!(chrome_extensions(&root, "chrome").is_err());
    }
}
