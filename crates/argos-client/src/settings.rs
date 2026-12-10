//! De onde o cliente tira a configuração (SPEC-015, P-12, P-16 e P-17).
//!
//! Instalado pelo MSI, existe `HKLM\SOFTWARE\Argos`. Aí o cliente lê só o registro, que o
//! aluno não altera, e ignora as variáveis `ARGOS_*`: o aluno poderia criá-las para apontar
//! o cliente para uma API falsa. A fila fica em `%LOCALAPPDATA%\Argos`, no perfil de cada
//! aluno, que outro aluno do mesmo computador não abre.
//!
//! Sem a chave, vale o modo de desenvolvimento, com as variáveis de ambiente de sempre.

use std::path::PathBuf;

pub use argos_common::update::REGISTRY_KEY;
use argos_common::update::{MANIFEST_URL, REGISTRY_UPDATE_URL, UpdateKey};
/// API local do desenvolvimento.
pub const DEV_API: &str = "http://localhost:8080/api/v1";
/// Realm local do desenvolvimento, igual ao `application-local.yml` do backend, para o
/// `iss` do token bater com o que a API espera.
pub const DEV_ISSUER: &str = "http://localhost:8081/realms/argos-dev";

/// Valores de `HKLM\SOFTWARE\Argos`. Vazio conta como ausente.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Installed {
    pub api_base_url: Option<String>,
    pub keycloak_issuer: Option<String>,
    pub update_url: Option<String>,
}

/// O que o cliente lê da máquina; nos testes, valores fixos.
pub trait Source {
    /// `None` quando a chave do registro não existe: modo de desenvolvimento.
    fn installed(&self) -> Option<Installed>;
    fn var(&self, name: &str) -> Option<String>;
    /// `%LOCALAPPDATA%` do usuário do Windows.
    fn local_app_data(&self) -> Option<PathBuf>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Installed,
    Development,
}

/// Onde procurar a versão nova e com que chave conferir (D-04).
#[derive(Debug, Clone)]
pub struct UpdateSource {
    pub manifest_url: String,
    pub key: UpdateKey,
    /// Instalado, só `https`; no desenvolvimento, aceita um servidor local.
    pub https_only: bool,
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub mode: Mode,
    pub api_base_url: String,
    pub keycloak_issuer: String,
    /// Só no desenvolvimento; instalado, o serviço fica em `/evidence` na origem da API.
    pub evidence_base_url: Option<String>,
    /// Pasta da fila. `None` no desenvolvimento sem `ARGOS_STATE_DIR`: só login e páginas.
    pub state_dir: Option<PathBuf>,
    /// `None` sem chave pública da release ou, no desenvolvimento, sem as duas variáveis.
    pub update: Option<UpdateSource>,
}

/// Instalação que não dá para usar. A mensagem diz o que o administrador precisa fazer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    #[error(
        "instalação incompleta: falta {0} em HKLM\\SOFTWARE\\Argos; reinstale o ARGOS com API_URL e KEYCLOAK_ISSUER"
    )]
    Missing(&'static str),
    #[error("instalação inválida: {0} em HKLM\\SOFTWARE\\Argos precisa começar com https://")]
    NotHttps(&'static str),
    #[error("não foi possível achar a pasta de dados do usuário do Windows")]
    NoProfile,
}

/// Lê a configuração: o registro, se o cliente está instalado; senão, o ambiente.
pub fn resolve(source: &impl Source) -> Result<Settings, SettingsError> {
    match source.installed() {
        Some(installed) => installed_settings(installed, source.local_app_data()),
        None => Ok(development(source)),
    }
}

fn installed_settings(
    installed: Installed,
    local_app_data: Option<PathBuf>,
) -> Result<Settings, SettingsError> {
    let api_base_url = https(installed.api_base_url, "ApiBaseUrl")?;
    let keycloak_issuer = https(installed.keycloak_issuer, "KeycloakIssuer")?;
    let manifest_url = match filled(installed.update_url) {
        Some(url) if url.starts_with("https://") => url,
        Some(_) => return Err(SettingsError::NotHttps("UpdateUrl")),
        None => MANIFEST_URL.to_string(),
    };
    let state_dir = local_app_data
        .ok_or(SettingsError::NoProfile)?
        .join("Argos");
    Ok(Settings {
        mode: Mode::Installed,
        api_base_url,
        keycloak_issuer,
        evidence_base_url: None,
        state_dir: Some(state_dir),
        update: UpdateKey::release().map(|key| UpdateSource {
            manifest_url,
            key,
            https_only: true,
        }),
    })
}

fn development(source: &impl Source) -> Settings {
    let var = |name: &str| filled(source.var(name));
    let update = match (var("ARGOS_UPDATE_URL"), var("ARGOS_UPDATE_PUBLIC_KEY")) {
        (Some(manifest_url), Some(key)) => {
            UpdateKey::from_base64(&key).ok().map(|key| UpdateSource {
                manifest_url,
                key,
                https_only: false,
            })
        }
        _ => None,
    };
    Settings {
        mode: Mode::Development,
        api_base_url: var("ARGOS_API_BASE_URL").unwrap_or_else(|| DEV_API.to_string()),
        keycloak_issuer: var("ARGOS_KEYCLOAK_ISSUER").unwrap_or_else(|| DEV_ISSUER.to_string()),
        evidence_base_url: var("ARGOS_EVIDENCE_BASE_URL"),
        state_dir: var("ARGOS_STATE_DIR").map(PathBuf::from),
        update,
    }
}

fn filled(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn https(value: Option<String>, name: &'static str) -> Result<String, SettingsError> {
    let value = filled(value).ok_or(SettingsError::Missing(name))?;
    if value.starts_with("https://") {
        Ok(value)
    } else {
        Err(SettingsError::NotHttps(name))
    }
}

/// A máquina de verdade: registro de 64 bits, variáveis do processo e pasta do perfil.
#[cfg(windows)]
pub struct WindowsSource;

#[cfg(windows)]
impl Source for WindowsSource {
    fn installed(&self) -> Option<Installed> {
        let key = registry::Key::open_hklm(REGISTRY_KEY)?;
        Some(Installed {
            api_base_url: key.string("ApiBaseUrl"),
            keycloak_issuer: key.string("KeycloakIssuer"),
            update_url: key.string(REGISTRY_UPDATE_URL),
        })
    }

    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn local_app_data(&self) -> Option<PathBuf> {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{
            FOLDERID_LocalAppData, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
        };

        // SAFETY: o GUID é uma constante do Windows; sem token, vale o usuário do processo.
        let path =
            unsafe { SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DEFAULT, None) }.ok()?;
        // SAFETY: o Windows devolveu um texto UTF-16 terminado em zero.
        let text = unsafe { path.to_string() }.ok();
        // SAFETY: o texto foi alocado pelo Windows e é liberado uma vez só.
        unsafe { CoTaskMemFree(Some(path.as_ptr().cast())) };
        text.map(PathBuf::from)
    }
}

/// O atualizador terminou a volta deste login sem instalar a versão nova (P-20): o
/// ingresso não espera mais por ela.
#[cfg(windows)]
pub fn updater_gave_up() -> bool {
    registry::Key::open_hklm(REGISTRY_KEY)
        .and_then(|key| key.string(argos_common::update::REGISTRY_NOT_INSTALLED))
        .is_some()
}

/// Arquivo comum da máquina, criado e protegido pelo MSI; nunca vem do ambiente.
#[cfg(windows)]
pub fn update_lock_path() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_ProgramData, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: pasta comum da máquina; a memória devolvida é liberada abaixo.
    let path =
        unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramData, KF_FLAG_DEFAULT, None) }.ok()?;
    let text = unsafe { path.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(path.as_ptr().cast())) };
    Some(
        PathBuf::from(text?)
            .join("Argos")
            .join(argos_common::update::COORDINATION_FILE),
    )
}

/// Leitura de textos de `HKLM`, na visão de 64 bits, que é onde o MSI grava.
#[cfg(windows)]
pub(crate) mod registry {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, RRF_RT_REG_SZ, RegCloseKey,
        RegGetValueW, RegOpenKeyExW,
    };
    use windows::core::{HSTRING, PCWSTR};

    pub(crate) struct Key(HKEY);

    impl Key {
        pub(crate) fn open_hklm(path: &str) -> Option<Self> {
            let mut key = HKEY::default();
            // SAFETY: o caminho é um HSTRING válido e `key` recebe o handle aberto.
            let status = unsafe {
                RegOpenKeyExW(
                    HKEY_LOCAL_MACHINE,
                    &HSTRING::from(path),
                    None,
                    KEY_READ | KEY_WOW64_64KEY,
                    &mut key,
                )
            };
            (status == ERROR_SUCCESS).then_some(Self(key))
        }

        /// Valor `REG_SZ`; ausente, de outro tipo ou grande demais, `None`.
        pub(crate) fn string(&self, name: &str) -> Option<String> {
            let name = HSTRING::from(name);
            let mut buffer = vec![0u16; 4096];
            let mut bytes = u32::try_from(buffer.len() * 2).ok()?;
            // SAFETY: o buffer tem `bytes` bytes e o Windows escreve no máximo isso.
            let status = unsafe {
                RegGetValueW(
                    self.0,
                    PCWSTR::null(),
                    &name,
                    RRF_RT_REG_SZ,
                    None,
                    Some(buffer.as_mut_ptr().cast()),
                    Some(&mut bytes),
                )
            };
            if status != ERROR_SUCCESS {
                return None;
            }
            let chars = usize::try_from(bytes).ok()? / 2;
            let text = &buffer[..chars.min(buffer.len())];
            let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
            String::from_utf16(&text[..end]).ok()
        }
    }

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: o handle veio do RegOpenKeyExW e é fechado uma vez só.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[derive(Default)]
    struct Fake {
        installed: Option<Installed>,
        vars: HashMap<&'static str, &'static str>,
        profile: Option<PathBuf>,
    }

    impl Source for Fake {
        fn installed(&self) -> Option<Installed> {
            self.installed.clone()
        }
        fn var(&self, name: &str) -> Option<String> {
            self.vars.get(name).map(|value| (*value).to_string())
        }
        fn local_app_data(&self) -> Option<PathBuf> {
            self.profile.clone()
        }
    }

    fn installed() -> Installed {
        Installed {
            api_base_url: Some("https://argos.example.invalid/api/v1".into()),
            keycloak_issuer: Some("https://argos.example.invalid/auth/realms/argos".into()),
            update_url: None,
        }
    }

    /// Variáveis que um aluno criaria para desviar o cliente instalado.
    fn hostile_vars() -> HashMap<&'static str, &'static str> {
        HashMap::from([
            ("ARGOS_API_BASE_URL", "http://127.0.0.1:9/api/v1"),
            ("ARGOS_KEYCLOAK_ISSUER", "http://127.0.0.1:9/realms/falso"),
            ("ARGOS_EVIDENCE_BASE_URL", "http://127.0.0.1:9/evidence"),
            ("ARGOS_STATE_DIR", r"C:\Users\Public\fila"),
            ("ARGOS_UPDATE_URL", "http://127.0.0.1:9/argos-update.json"),
            ("ARGOS_UPDATE_PUBLIC_KEY", "AAAA"),
        ])
    }

    #[test]
    fn installed_reads_only_the_registry_and_ignores_the_environment() {
        let source = Fake {
            installed: Some(installed()),
            vars: hostile_vars(),
            profile: Some(PathBuf::from(r"C:\Users\aluno\AppData\Local")),
        };
        let settings = resolve(&source).unwrap();
        assert_eq!(settings.mode, Mode::Installed);
        assert_eq!(
            settings.api_base_url,
            "https://argos.example.invalid/api/v1"
        );
        assert_eq!(
            settings.keycloak_issuer,
            "https://argos.example.invalid/auth/realms/argos"
        );
        assert_eq!(settings.evidence_base_url, None);
        assert_eq!(
            settings.state_dir,
            Some(PathBuf::from(r"C:\Users\aluno\AppData\Local").join("Argos"))
        );
        // Sem chave pública da release no código, não há de onde aceitar atualização.
        assert_eq!(settings.update.is_some(), UpdateKey::release().is_some());
        if let Some(update) = settings.update {
            assert_eq!(update.manifest_url, MANIFEST_URL);
            assert!(update.https_only);
        }
    }

    #[test]
    fn an_incomplete_or_plain_http_installation_is_refused_with_what_to_fix() {
        let profile = Some(PathBuf::from(r"C:\perfil"));
        let mut missing = installed();
        missing.api_base_url = Some("  ".into());
        assert_eq!(
            installed_settings(missing, profile.clone()).unwrap_err(),
            SettingsError::Missing("ApiBaseUrl")
        );
        let mut plain = installed();
        plain.keycloak_issuer = Some("http://argos.example.invalid/auth/realms/argos".into());
        assert_eq!(
            installed_settings(plain, profile.clone()).unwrap_err(),
            SettingsError::NotHttps("KeycloakIssuer")
        );
        let mut mirror = installed();
        mirror.update_url = Some("http://espelho.invalid/argos-update.json".into());
        assert_eq!(
            installed_settings(mirror, profile).unwrap_err(),
            SettingsError::NotHttps("UpdateUrl")
        );
        assert_eq!(
            installed_settings(installed(), None).unwrap_err(),
            SettingsError::NoProfile
        );
        assert!(
            SettingsError::Missing("ApiBaseUrl")
                .to_string()
                .contains("API_URL")
        );
    }

    #[test]
    fn a_mirror_set_by_the_installer_replaces_github() {
        let mut values = installed();
        values.update_url = Some("https://espelho.invalid/argos-update.json".into());
        let settings = installed_settings(values, Some(PathBuf::from(r"C:\perfil"))).unwrap();
        if let Some(update) = settings.update {
            assert_eq!(
                update.manifest_url,
                "https://espelho.invalid/argos-update.json"
            );
        }
    }

    #[test]
    fn development_keeps_the_environment_variables_of_today() {
        let settings = resolve(&Fake::default()).unwrap();
        assert_eq!(settings.mode, Mode::Development);
        assert_eq!(settings.api_base_url, DEV_API);
        assert_eq!(settings.keycloak_issuer, DEV_ISSUER);
        assert_eq!(settings.state_dir, None);
        assert!(settings.update.is_none());

        let source = Fake {
            vars: HashMap::from([
                ("ARGOS_API_BASE_URL", "http://127.0.0.1:8080/api/v1"),
                (
                    "ARGOS_KEYCLOAK_ISSUER",
                    "http://127.0.0.1:8081/realms/argos-dev",
                ),
                ("ARGOS_EVIDENCE_BASE_URL", "http://127.0.0.1:8082"),
                ("ARGOS_STATE_DIR", r"C:\temp\argos"),
                (
                    "ARGOS_UPDATE_URL",
                    "http://127.0.0.1:9000/argos-update.json",
                ),
                (
                    "ARGOS_UPDATE_PUBLIC_KEY",
                    "BProIPU57y3FJ0nYgDsQsW42OczDFjOL7sHtHCshu1wagVliZuwJy6P2ylg/OkNewKEkZUyHW+uQDzrGInNyklU=",
                ),
            ]),
            ..Fake::default()
        };
        let settings = resolve(&source).unwrap();
        assert_eq!(settings.api_base_url, "http://127.0.0.1:8080/api/v1");
        assert_eq!(
            settings.evidence_base_url.as_deref(),
            Some("http://127.0.0.1:8082")
        );
        assert_eq!(settings.state_dir, Some(PathBuf::from(r"C:\temp\argos")));
        let update = settings.update.unwrap();
        assert_eq!(
            update.manifest_url,
            "http://127.0.0.1:9000/argos-update.json"
        );
        assert!(!update.https_only);
    }

    #[cfg(windows)]
    #[test]
    fn the_real_machine_answers_without_failing() {
        // Na máquina de desenvolvimento normalmente não há instalação; com ou sem ela,
        // a leitura não pode falhar, e a pasta do perfil existe.
        let source = WindowsSource;
        let _ = source.installed();
        assert!(
            source
                .local_app_data()
                .is_some_and(|path| path.is_absolute())
        );
    }
}
