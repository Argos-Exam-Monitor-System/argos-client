//! Arquivo de versão da atualização automática do cliente (SPEC-015, D-04, P-18 e P-19).
//!
//! Cada release do argos-client publica o MSI, o `argos-update.json` e a assinatura dele
//! (`argos-update.json.sig`): ECDSA P-256 com SHA-256 sobre os bytes exatos do arquivo, no
//! formato DER que o `openssl dgst -sha256 -sign` gera. O cliente e o atualizador só
//! aceitam a versão nova quando a assinatura confere com a chave pública embutida aqui.
//! A origem dos arquivos (GitHub ou um espelho) não precisa ser confiável.

use std::fmt;
use std::str::FromStr;

use base64::{Engine, engine::general_purpose::STANDARD};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use serde::Deserialize;

pub mod coordination;

/// Onde procurar a versão nova, quando o MSI não troca o endereço (`UPDATE_URL`).
pub const MANIFEST_URL: &str = "https://github.com/Argos-Exam-Monitor-System/argos-client/releases/latest/download/argos-update.json";
/// Chave do registro gravada pelo MSI, na visão de 64 bits (P-16).
pub const REGISTRY_KEY: &str = r"SOFTWARE\Argos";
/// Endereço do arquivo de versão escolhido na instalação (`UPDATE_URL`), opcional.
pub const REGISTRY_UPDATE_URL: &str = "UpdateUrl";
/// Versão instalada, gravada pelo MSI; é com ela que o atualizador compara.
pub const REGISTRY_VERSION: &str = "Version";
/// Gravado pelo atualizador quando termina a volta do login sem instalar a versão nova:
/// prova em andamento, falha de rede ou de instalação. Com ele, o cliente não trava o
/// ingresso (P-20). O atualizador apaga o valor ao começar cada volta.
pub const REGISTRY_NOT_INSTALLED: &str = "UpdateNotInstalled";
/// Sinal de prova em andamento que o cliente mantém no namespace da sessão
/// (`Local\ArgosMonitoring`) e o atualizador procura como `Session\{id}\ArgosMonitoring`
/// (P-22).
pub const MONITORING_FLAG: &str = "ArgosMonitoring";
/// Arquivo estável em ProgramData\\Argos, criado pelo instalador, sem dados do aluno.
pub const COORDINATION_FILE: &str = "update.lock";
/// A assinatura fica ao lado do arquivo de versão, com este sufixo.
pub const SIGNATURE_SUFFIX: &str = ".sig";
/// Limite do arquivo de versão; o real tem poucas centenas de bytes.
pub const MAX_MANIFEST_BYTES: usize = 16 * 1024;
/// Uma assinatura P-256 em DER tem no máximo 72 bytes.
pub const MAX_SIGNATURE_BYTES: usize = 128;
/// Limite do MSI baixado.
pub const MAX_MSI_BYTES: u64 = 256 * 1024 * 1024;
const MAX_URL_LEN: usize = 2048;

/// Base64 dos 65 bytes SEC1 da chave pública da release. `SEM-CHAVE` é o marcador de
/// uma instalação ainda não provisionada; sem chave nenhuma atualização é aceita.
/// A chave privada correspondente fica fora do repositório (README, "Atualização automática").
const RELEASE_KEY: &str = include_str!("update_public_key.txt");
const NO_KEY: &str = "SEM-CHAVE";

/// Por que um arquivo de versão foi recusado. Nenhuma variante carrega o conteúdo recebido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UpdateError {
    #[error("chave pública da atualização inválida")]
    Key,
    #[error("assinatura do arquivo de versão inválida")]
    Signature,
    #[error("arquivo de versão inválido")]
    Manifest,
}

/// Versão `X.Y.Z` do cliente, só com números, como a do workspace e a da tag `vX.Y.Z`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    major: u32,
    minor: u32,
    patch: u32,
}

impl Version {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }
}

impl FromStr for Version {
    type Err = UpdateError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.split('.');
        let mut next = || -> Result<u32, UpdateError> {
            let part = parts.next().ok_or(UpdateError::Manifest)?;
            let digits =
                !part.is_empty() && part.len() <= 9 && part.bytes().all(|b| b.is_ascii_digit());
            // Sem zero à esquerda, para "1.02.0" não valer igual a "1.2.0".
            if !digits || (part.len() > 1 && part.starts_with('0')) {
                return Err(UpdateError::Manifest);
            }
            part.parse().map_err(|_| UpdateError::Manifest)
        };
        let version = Self::new(next()?, next()?, next()?);
        if parts.next().is_some() {
            return Err(UpdateError::Manifest);
        }
        Ok(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// O que o arquivo de versão diz, já conferido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub version: Version,
    /// Endereço `https` do MSI.
    pub msi_url: String,
    pub sha256: [u8; 32],
    pub size: u64,
}

impl Manifest {
    /// Só uma versão maior que a instalada é atualização; igual ou menor, nunca.
    pub fn is_newer_than(&self, installed: Version) -> bool {
        self.version > installed
    }

    /// O MSI baixado é o do arquivo de versão: mesmo tamanho e mesmo SHA-256.
    pub fn matches(&self, size: u64, sha256: &[u8]) -> bool {
        self.size == size && self.sha256.as_slice() == sha256
    }
}

#[derive(Deserialize)]
struct RawManifest {
    version: String,
    msi_url: String,
    sha256: String,
    size: u64,
}

/// Chave pública que confere o arquivo de versão.
#[derive(Debug, Clone)]
pub struct UpdateKey(VerifyingKey);

impl UpdateKey {
    /// Base64 dos bytes SEC1 do ponto público.
    pub fn from_base64(text: &str) -> Result<Self, UpdateError> {
        let bytes = STANDARD.decode(text.trim()).map_err(|_| UpdateError::Key)?;
        VerifyingKey::from_sec1_bytes(&bytes)
            .map(Self)
            .map_err(|_| UpdateError::Key)
    }

    /// A chave da release, embutida no código. `None` enquanto não houver chave.
    pub fn release() -> Option<Self> {
        let text = RELEASE_KEY.trim();
        (text != NO_KEY)
            .then(|| Self::from_base64(text).ok())
            .flatten()
    }

    /// Confere a assinatura sobre os bytes exatos e depois o conteúdo (P-19).
    pub fn verify(&self, manifest: &[u8], signature: &[u8]) -> Result<Manifest, UpdateError> {
        if manifest.len() > MAX_MANIFEST_BYTES || signature.len() > MAX_SIGNATURE_BYTES {
            return Err(UpdateError::Signature);
        }
        let signature = Signature::from_der(signature).map_err(|_| UpdateError::Signature)?;
        self.0
            .verify(manifest, &signature)
            .map_err(|_| UpdateError::Signature)?;
        let raw: RawManifest =
            serde_json::from_slice(manifest).map_err(|_| UpdateError::Manifest)?;
        let version = raw.version.parse()?;
        if !valid_url(&raw.msi_url) {
            return Err(UpdateError::Manifest);
        }
        let mut sha256 = [0; 32];
        let lower_hex = raw.sha256.len() == 64
            && raw
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !lower_hex || hex::decode_to_slice(&raw.sha256, &mut sha256).is_err() {
            return Err(UpdateError::Manifest);
        }
        if raw.size == 0 || raw.size > MAX_MSI_BYTES {
            return Err(UpdateError::Manifest);
        }
        Ok(Manifest {
            version,
            msi_url: raw.msi_url,
            sha256,
            size: raw.size,
        })
    }
}

/// `https`, com host, sem espaço nem caractere de controle e de tamanho razoável.
fn valid_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    url.len() <= MAX_URL_LEN
        && !host.is_empty()
        && !host.contains('@')
        && url.bytes().all(|b| b.is_ascii_graphic())
}

/// Endereço da assinatura de um arquivo de versão.
pub fn signature_url(manifest_url: &str) -> String {
    format!("{manifest_url}{SIGNATURE_SUFFIX}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{SigningKey, signature::Signer};

    fn key() -> (SigningKey, UpdateKey) {
        let signing = SigningKey::from_slice(&[7; 32]).unwrap();
        let point = signing.verifying_key().to_sec1_point(false);
        let public = UpdateKey::from_base64(&STANDARD.encode(point.as_bytes())).unwrap();
        (signing, public)
    }

    fn signed(signing: &SigningKey, manifest: &str) -> Vec<u8> {
        let signature: Signature = signing.sign(manifest.as_bytes());
        signature.to_der().as_bytes().to_vec()
    }

    fn manifest(version: &str, url: &str, sha: &str, size: u64) -> String {
        format!(r#"{{"version":"{version}","msi_url":"{url}","sha256":"{sha}","size":{size}}}"#)
    }

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const URL: &str = "https://github.com/Argos-Exam-Monitor-System/argos-client/releases/download/v0.2.0/argos-client-0.2.0.msi";

    #[test]
    fn versions_are_three_numbers_without_leading_zeros() {
        assert_eq!("0.2.10".parse(), Ok(Version::new(0, 2, 10)));
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "v1.2.3",
            "1.02.3",
            "1.2.-3",
            "1.2.3-rc1",
            "1..3",
            "1.2.9999999999",
        ] {
            assert_eq!(bad.parse::<Version>(), Err(UpdateError::Manifest), "{bad}");
        }
        assert!(Version::new(0, 10, 0) > Version::new(0, 9, 9));
        assert_eq!(Version::new(1, 0, 7).to_string(), "1.0.7");
    }

    #[test]
    fn a_signed_manifest_is_read_and_compared_with_the_installed_version() {
        let (signing, public) = key();
        let text = manifest("0.2.0", URL, SHA, 4096);
        let read = public
            .verify(text.as_bytes(), &signed(&signing, &text))
            .unwrap();
        assert_eq!(read.version, Version::new(0, 2, 0));
        assert_eq!(read.msi_url, URL);
        assert!(read.is_newer_than(Version::new(0, 1, 0)));
        assert!(!read.is_newer_than(Version::new(0, 2, 0)));
        assert!(!read.is_newer_than(Version::new(0, 3, 0)));
        let digest = hex::decode(SHA).unwrap();
        assert!(read.matches(4096, &digest));
        assert!(!read.matches(4095, &digest));
        assert!(!read.matches(4096, &[0; 32]));
    }

    #[test]
    fn any_change_to_the_signed_bytes_or_another_key_is_refused() {
        let (signing, public) = key();
        let text = manifest("0.2.0", URL, SHA, 4096);
        let signature = signed(&signing, &text);
        let changed = text.replace("4096", "4097");
        assert_eq!(
            public.verify(changed.as_bytes(), &signature),
            Err(UpdateError::Signature)
        );
        let other = SigningKey::from_slice(&[9; 32]).unwrap();
        assert_eq!(
            public.verify(text.as_bytes(), &signed(&other, &text)),
            Err(UpdateError::Signature)
        );
        assert_eq!(
            public.verify(text.as_bytes(), b"nao e DER"),
            Err(UpdateError::Signature)
        );
        assert_eq!(
            public.verify(text.as_bytes(), &[]),
            Err(UpdateError::Signature)
        );
        let huge = vec![b' '; MAX_MANIFEST_BYTES + 1];
        assert_eq!(
            public.verify(&huge, &signature),
            Err(UpdateError::Signature)
        );
    }

    #[test]
    fn a_validly_signed_manifest_with_bad_content_is_still_refused() {
        let (signing, public) = key();
        let bad = [
            manifest("0.2", URL, SHA, 4096),
            manifest("0.2.0", "http://github.com/argos.msi", SHA, 4096),
            manifest("0.2.0", "https:///argos.msi", SHA, 4096),
            manifest("0.2.0", "https://user@github.com/argos.msi", SHA, 4096),
            manifest("0.2.0", "https://github.com/argos 1.msi", SHA, 4096),
            manifest("0.2.0", URL, &SHA.to_uppercase(), 4096),
            manifest("0.2.0", URL, &SHA[..62], 4096),
            manifest("0.2.0", URL, SHA, 0),
            manifest("0.2.0", URL, SHA, MAX_MSI_BYTES + 1),
            r#"{"version":"0.2.0"}"#.to_string(),
            "não é JSON".to_string(),
        ];
        for text in bad {
            assert_eq!(
                public.verify(text.as_bytes(), &signed(&signing, &text)),
                Err(UpdateError::Manifest),
                "{text}"
            );
        }
    }

    #[test]
    fn signatures_made_by_openssl_are_accepted() {
        // Gerados com `openssl ecparam -name prime256v1 -genkey` e
        // `openssl dgst -sha256 -sign`, numa chave de teste descartada depois.
        let public = UpdateKey::from_base64(OPENSSL_PUBLIC).unwrap();
        for signature in OPENSSL_SIGNATURES {
            let der = STANDARD.decode(signature).unwrap();
            let read = public.verify(OPENSSL_MANIFEST.as_bytes(), &der).unwrap();
            assert_eq!(read.version, Version::new(0, 2, 0));
        }
    }

    #[test]
    fn the_release_key_is_absent_or_valid() {
        let text = RELEASE_KEY.trim();
        assert!(text == NO_KEY || UpdateKey::from_base64(text).is_ok());
        assert_eq!(UpdateKey::release().is_some(), text != NO_KEY);
    }

    #[test]
    fn keys_that_are_not_p256_points_are_refused() {
        assert_eq!(
            UpdateKey::from_base64("SEM-CHAVE").unwrap_err(),
            UpdateError::Key
        );
        assert_eq!(
            UpdateKey::from_base64(&STANDARD.encode([4; 65])).unwrap_err(),
            UpdateError::Key
        );
        assert_eq!(signature_url(MANIFEST_URL), format!("{MANIFEST_URL}.sig"));
    }

    const OPENSSL_MANIFEST: &str = r#"{"version":"0.2.0","msi_url":"https://github.com/Argos-Exam-Monitor-System/argos-client/releases/download/v0.2.0/argos-client-0.2.0.msi","sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","size":4096}"#;
    const OPENSSL_PUBLIC: &str =
        "BProIPU57y3FJ0nYgDsQsW42OczDFjOL7sHtHCshu1wagVliZuwJy6P2ylg/OkNewKEkZUyHW+uQDzrGInNyklU=";
    const OPENSSL_SIGNATURES: [&str; 4] = [
        "MEUCIAeMql+HrK+THFscg31sqcug4XoD1Qd65A+Ry44N855rAiEAqfOkJgVg6WrnG4HCnkGfGM9PXpVHJ4C5UHb/5yH9Lf4=",
        "MEQCIBOBlW6cOiyvSxB52aM1YDv/qXU2liQc6/lZK2BtGCr3AiBMJgaPOwe6dWRN6EI/z002fcFvPIAasaqUugHPpz1vZQ==",
        "MEUCIGYnSMNT5SEKBDTfw3ISs/GQPRkIC65Oke3T6b/UDIBgAiEAmUD8/9pRztwiiVZ4oQRLdpGrbmYBxj68JtSnksI1jk0=",
        "MEUCIHH/ofeTp/jmQ8Ctlq4bK+XpZmzMBvQCPz2ZgOywFTpAAiEAwsFLPYeJkxHGInJ6dGGeCBz/ZPLf8gDuWpUy2I/reAk=",
    ];
}
