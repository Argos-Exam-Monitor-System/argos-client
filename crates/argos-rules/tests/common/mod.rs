//! Apoio dos testes de regras: blacklist sintética assinada com uma chave de teste.

use argos_common::{Jwk, Jwks, SignedBlacklist, VerifiedBlacklist, canonical_json};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::{Value, json};

/// Blacklist sintética assinada com uma chave pública de teste.
pub fn blacklist(version: i32, items: Value) -> VerifiedBlacklist {
    let key = SigningKey::from_slice(&[1; 32]).unwrap();
    let canonical = canonical_json(&json!({"version": version, "items": items})).unwrap();
    let signature: Signature = key.sign(canonical.as_bytes());
    let point = key.verifying_key().to_sec1_point(false);
    let keys = Jwks {
        keys: vec![Jwk {
            kid: "synthetic-key".into(),
            kty: "EC".into(),
            crv: "P-256".into(),
            alg: "ES256".into(),
            key_use: "sig".into(),
            x: URL_SAFE_NO_PAD.encode(point.x().unwrap()),
            y: URL_SAFE_NO_PAD.encode(point.y().unwrap()),
        }],
    };
    let signed = SignedBlacklist {
        version,
        items,
        kid: "synthetic-key".into(),
        signature: URL_SAFE_NO_PAD.encode(signature.to_bytes()),
    };
    VerifiedBlacklist::verify(&signed, version, &keys, None).unwrap()
}

pub fn item(name: &str, rules: Value) -> Value {
    json!({"id": "10000000-0000-4000-8000-000000000001", "name": name,
           "category": "program", "source": "catalog", "rules": rules})
}
