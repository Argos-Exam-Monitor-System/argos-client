//! Arquivo de versão e MSI pela rede (SPEC-015, P-18 e P-19).
//!
//! Instalado, o atualizador só fala `https`. O arquivo de versão é aceito só com a
//! assinatura da release; o MSI é baixado com limite de tamanho e conferido pelo
//! tamanho e pelo SHA-256 desse arquivo assinado. A origem (GitHub ou um espelho) não
//! precisa ser confiável.

use std::path::Path;
use std::time::Duration;

use argos_common::update::{
    MAX_MANIFEST_BYTES, MAX_SIGNATURE_BYTES, Manifest, UpdateError, UpdateKey, signature_url,
};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Sem receber nada por este tempo, o pedido desiste.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// Tempo máximo do arquivo de versão e da assinatura.
const SMALL_TIMEOUT: Duration = Duration::from_secs(30);
/// Tempo máximo do MSI, mesmo numa rede lenta de laboratório.
const MSI_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Por que a procura ou o download falhou. Nenhuma variante carrega o que veio da rede.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FetchError {
    #[error("sem resposta da origem")]
    Network,
    #[error("a origem respondeu {0}")]
    Status(u16),
    #[error("resposta maior que o limite")]
    TooLarge,
    #[error(transparent)]
    Update(#[from] UpdateError),
    #[error("MSI com tamanho ou SHA-256 diferente do arquivo de versão")]
    Mismatch,
    #[error("não foi possível gravar o MSI")]
    Disk,
}

/// Procura e download pela rede, com a chave pública que confere o arquivo de versão.
pub struct Fetcher {
    client: reqwest::Client,
    manifest_url: String,
    key: UpdateKey,
}

impl Fetcher {
    /// Instalado, `https_only` é sempre `true`; os testes usam um servidor local.
    pub fn new(manifest_url: &str, key: UpdateKey, https_only: bool) -> Result<Self, FetchError> {
        let client = reqwest::Client::builder()
            .https_only(https_only)
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .build()
            .map_err(|_| FetchError::Network)?;
        Ok(Self {
            client,
            manifest_url: manifest_url.to_string(),
            key,
        })
    }

    /// Arquivo de versão conferido; `None` enquanto não há release com ele (`404`).
    pub async fn manifest(&self) -> Result<Option<Manifest>, FetchError> {
        let Some(manifest) = self.small(&self.manifest_url, MAX_MANIFEST_BYTES).await? else {
            return Ok(None);
        };
        let signature = self
            .small(&signature_url(&self.manifest_url), MAX_SIGNATURE_BYTES)
            .await?
            .ok_or(FetchError::Status(404))?;
        Ok(Some(self.key.verify(&manifest, &signature)?))
    }

    /// Baixa o MSI do arquivo de versão para `path` e confere tamanho e SHA-256. Se não
    /// conferir, apaga o que baixou.
    pub async fn msi(&self, manifest: &Manifest, path: &Path) -> Result<(), FetchError> {
        self.msi_from(&manifest.msi_url, manifest, path).await
    }

    async fn msi_from(
        &self,
        url: &str,
        manifest: &Manifest,
        path: &Path,
    ) -> Result<(), FetchError> {
        let result = self.download(url, manifest, path).await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(path).await;
        }
        result
    }

    async fn small(&self, url: &str, limit: usize) -> Result<Option<Vec<u8>>, FetchError> {
        let mut response = self
            .client
            .get(url)
            .timeout(SMALL_TIMEOUT)
            .send()
            .await
            .map_err(|_| FetchError::Network)?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(FetchError::Status(response.status().as_u16()));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| FetchError::Network)? {
            if body.len() + chunk.len() > limit {
                return Err(FetchError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Some(body))
    }

    async fn download(
        &self,
        url: &str,
        manifest: &Manifest,
        path: &Path,
    ) -> Result<(), FetchError> {
        let mut response = self
            .client
            .get(url)
            .timeout(MSI_TIMEOUT)
            .send()
            .await
            .map_err(|_| FetchError::Network)?;
        if !response.status().is_success() {
            return Err(FetchError::Status(response.status().as_u16()));
        }
        if response
            .content_length()
            .is_some_and(|length| length > manifest.size)
        {
            return Err(FetchError::TooLarge);
        }
        let mut file = tokio::fs::File::create(path)
            .await
            .map_err(|_| FetchError::Disk)?;
        let mut hasher = Sha256::new();
        let mut size: u64 = 0;
        while let Some(chunk) = response.chunk().await.map_err(|_| FetchError::Network)? {
            size = size.saturating_add(chunk.len() as u64);
            if size > manifest.size {
                return Err(FetchError::TooLarge);
            }
            hasher.update(&chunk);
            file.write_all(&chunk).await.map_err(|_| FetchError::Disk)?;
        }
        file.sync_all().await.map_err(|_| FetchError::Disk)?;
        drop(file);
        if manifest.matches(size, hasher.finalize().as_slice()) {
            Ok(())
        } else {
            Err(FetchError::Mismatch)
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use argos_common::update::Version;
    use axum::extract::{Path as UrlPath, State};
    use axum::http::StatusCode;
    use axum::routing::get;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use p256::ecdsa::{Signature, SigningKey, signature::Signer};

    use super::*;

    /// Arquivos servidos pelo servidor local, por nome.
    pub(crate) type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

    pub(crate) fn keys() -> (SigningKey, UpdateKey) {
        let signing = SigningKey::from_slice(&[9; 32]).unwrap();
        let point = signing.verifying_key().to_sec1_point(false);
        let public = UpdateKey::from_base64(&STANDARD.encode(point.as_bytes())).unwrap();
        (signing, public)
    }

    /// Arquivo de versão e assinatura DER, como o workflow de release gera.
    pub(crate) fn signed_manifest(
        signing: &SigningKey,
        version: &str,
        msi: &[u8],
    ) -> (Vec<u8>, Vec<u8>) {
        let manifest = format!(
            r#"{{"version":"{version}","msi_url":"https://github.com/Argos-Exam-Monitor-System/argos-client/releases/download/v{version}/argos-client-{version}.msi","sha256":"{}","size":{}}}"#,
            hex::encode(Sha256::digest(msi)),
            msi.len()
        );
        let signature: Signature = signing.sign(manifest.as_bytes());
        (
            manifest.into_bytes(),
            signature.to_der().as_bytes().to_vec(),
        )
    }

    async fn serve_file(
        State(files): State<Files>,
        UrlPath(name): UrlPath<String>,
    ) -> Result<Vec<u8>, StatusCode> {
        files
            .lock()
            .unwrap()
            .get(&name)
            .cloned()
            .ok_or(StatusCode::NOT_FOUND)
    }

    /// Servidor `http` local; devolve a base dos endereços.
    pub(crate) async fn server(files: Files) -> String {
        let router = axum::Router::new()
            .route("/{name}", get(serve_file))
            .with_state(files);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router).await });
        format!("http://{address}")
    }

    fn fetcher(base: &str, key: UpdateKey) -> Fetcher {
        Fetcher::new(&format!("{base}/argos-update.json"), key, false).unwrap()
    }

    const MSI: &[u8] = b"MSI sintetico para teste";

    #[tokio::test]
    async fn a_signed_manifest_is_accepted_and_anything_else_is_refused() {
        let (signing, key) = keys();
        let files = Files::default();
        let base = server(Arc::clone(&files)).await;
        let fetcher = fetcher(&base, key);
        // Nenhuma release com arquivo de versão ainda.
        assert_eq!(fetcher.manifest().await, Ok(None));

        let (manifest, signature) = signed_manifest(&signing, "0.2.0", MSI);
        files
            .lock()
            .unwrap()
            .insert("argos-update.json".into(), manifest.clone());
        // Arquivo sem assinatura ao lado: não vale.
        assert_eq!(fetcher.manifest().await, Err(FetchError::Status(404)));
        files
            .lock()
            .unwrap()
            .insert("argos-update.json.sig".into(), signature);
        let accepted = fetcher.manifest().await.unwrap().unwrap();
        assert_eq!(accepted.version, Version::new(0, 2, 0));

        // Um byte trocado no arquivo derruba a assinatura.
        let mut tampered = manifest;
        tampered[13] = b'9';
        files
            .lock()
            .unwrap()
            .insert("argos-update.json".into(), tampered);
        assert_eq!(
            fetcher.manifest().await,
            Err(FetchError::Update(UpdateError::Signature))
        );
        // Arquivo grande demais nem chega a ser conferido.
        files.lock().unwrap().insert(
            "argos-update.json".into(),
            vec![b' '; MAX_MANIFEST_BYTES + 1],
        );
        assert_eq!(fetcher.manifest().await, Err(FetchError::TooLarge));
    }

    #[tokio::test]
    async fn the_msi_must_have_the_size_and_hash_of_the_signed_manifest() {
        let (signing, key) = keys();
        let files = Files::default();
        let base = server(Arc::clone(&files)).await;
        let fetcher = fetcher(&base, key.clone());
        let (manifest, signature) = signed_manifest(&signing, "0.2.0", MSI);
        let manifest = key.verify(&manifest, &signature).unwrap();
        let dir = std::env::temp_dir().join(format!("argos-update-fetch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("argos-client-0.2.0.msi.part");
        let url = format!("{base}/argos-client-0.2.0.msi");

        files
            .lock()
            .unwrap()
            .insert("argos-client-0.2.0.msi".into(), MSI.to_vec());
        fetcher.msi_from(&url, &manifest, &path).await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), MSI);

        // Mesmo tamanho, outro conteúdo: apagado.
        let mut other = MSI.to_vec();
        other[0] = b'X';
        files
            .lock()
            .unwrap()
            .insert("argos-client-0.2.0.msi".into(), other);
        assert_eq!(
            fetcher.msi_from(&url, &manifest, &path).await,
            Err(FetchError::Mismatch)
        );
        assert!(!path.exists());

        // Maior que o arquivo de versão diz: para no meio e apaga.
        files
            .lock()
            .unwrap()
            .insert("argos-client-0.2.0.msi".into(), [MSI, b"mais"].concat());
        assert_eq!(
            fetcher.msi_from(&url, &manifest, &path).await,
            Err(FetchError::TooLarge)
        );
        assert!(!path.exists());

        files.lock().unwrap().clear();
        assert_eq!(
            fetcher.msi_from(&url, &manifest, &path).await,
            Err(FetchError::Status(404))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn installed_the_updater_refuses_plain_http() {
        let (_, key) = keys();
        let fetcher = Fetcher::new("http://127.0.0.1:9/argos-update.json", key, true).unwrap();
        assert_eq!(fetcher.manifest().await, Err(FetchError::Network));
    }
}
