//! ES256 sobre JCS de {version, items}. Assinatura R||S, nunca DER.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::canonical_json;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Jwk {
    pub kid: String,
    pub kty: String,
    pub crv: String,
    pub alg: String,
    #[serde(rename = "use")]
    pub key_use: String,
    pub x: String,
    pub y: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Jwks {
    pub keys: Vec<Jwk>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedBlacklist {
    pub version: i32,
    pub items: Value,
    pub signature: String,
    pub kid: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BlacklistItem {
    pub id: Uuid,
    pub name: String,
    pub category: String,
    pub source: String,
    pub rules: Value,
}

#[derive(Debug, Clone)]
pub struct VerifiedBlacklist {
    signed: SignedBlacklist,
    items: Vec<BlacklistItem>,
    canonical: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BlacklistError {
    #[error("chave pública da API não disponível")]
    UnknownKey,
    #[error("assinatura ou conteúdo da blacklist inválido")]
    Invalid,
    #[error("versão da blacklist incompatível")]
    Version,
}

impl VerifiedBlacklist {
    pub fn verify(
        candidate: &SignedBlacklist,
        announced: i32,
        jwks: &Jwks,
        previous: Option<&Self>,
    ) -> Result<Self, BlacklistError> {
        if candidate.version < 1
            || candidate.version != announced
            || previous.is_some_and(|old| candidate.version < old.version())
        {
            return Err(BlacklistError::Version);
        }
        let mut keys = jwks.keys.iter().filter(|key| key.kid == candidate.kid);
        let key = keys.next().ok_or(BlacklistError::UnknownKey)?;
        if keys.next().is_some()
            || key.kty != "EC"
            || key.crv != "P-256"
            || key.alg != "ES256"
            || key.key_use != "sig"
        {
            return Err(BlacklistError::Invalid);
        }
        let x = URL_SAFE_NO_PAD
            .decode(&key.x)
            .map_err(|_| BlacklistError::Invalid)?;
        let y = URL_SAFE_NO_PAD
            .decode(&key.y)
            .map_err(|_| BlacklistError::Invalid)?;
        if x.len() != 32 || y.len() != 32 {
            return Err(BlacklistError::Invalid);
        }
        let mut point = vec![4];
        point.extend(x);
        point.extend(y);
        let public = VerifyingKey::from_sec1_bytes(&point).map_err(|_| BlacklistError::Invalid)?;
        let bytes = URL_SAFE_NO_PAD
            .decode(&candidate.signature)
            .map_err(|_| BlacklistError::Invalid)?;
        let signature = Signature::from_slice(&bytes).map_err(|_| BlacklistError::Invalid)?;
        let canonical =
            canonical_json(&json!({"version":candidate.version,"items":candidate.items}))
                .map_err(|_| BlacklistError::Invalid)?;
        public
            .verify(canonical.as_bytes(), &signature)
            .map_err(|_| BlacklistError::Invalid)?;
        if previous
            .is_some_and(|old| old.version() == candidate.version && old.canonical != canonical)
        {
            return Err(BlacklistError::Version);
        }
        let items: Vec<BlacklistItem> =
            serde_json::from_value(candidate.items.clone()).map_err(|_| BlacklistError::Invalid)?;
        if items.iter().any(|item| {
            item.name.is_empty() || item.name.chars().count() > 150 || !item.rules.is_object()
        }) {
            return Err(BlacklistError::Invalid);
        }
        Ok(Self {
            signed: candidate.clone(),
            items,
            canonical,
        })
    }
    pub fn version(&self) -> i32 {
        self.signed.version
    }
    pub fn items(&self) -> &[BlacklistItem] {
        &self.items
    }
    pub fn signed(&self) -> &SignedBlacklist {
        &self.signed
    }
}
