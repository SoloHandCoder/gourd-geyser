//! Accounts of a made-up Microsoft: logins signed with keys that only the tests know, and all ways to cheat with them.
use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD};
use p384::ecdsa::signature::Signer;
use p384::ecdsa::{Signature, SigningKey};
use p384::pkcs8::EncodePublicKey;
use rsa::traits::PublicKeyParts;
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}
pub fn b64(b: &[u8]) -> String {
    BASE64_URL_SAFE_NO_PAD.encode(b)
}
pub fn un64(s: &str) -> Vec<u8> {
    BASE64_URL_SAFE_NO_PAD.decode(s.trim_end_matches('=').replace('+', "-").replace('/', "_")).unwrap()
}

/// The login service of Microsoft, as far as servers see it.
pub struct Service {
    pub key: rsa::RsaPrivateKey,
    pub issuer: String,
}
impl Service {
    pub fn new(issuer: &str) -> Self {
        Self { key: rsa::RsaPrivateKey::new(&mut rand::thread_rng(), 2048).unwrap(), issuer: issuer.into() }
    }
    /// The list of its public keys, as it's found on the web.
    pub fn keys(&self) -> String {
        let (n, e) = (b64(&self.key.n().to_bytes_be()), b64(&self.key.e().to_bytes_be()));
        json!({ "keys": [{ "kty": "RSA", "use": "sig", "alg": "RS256", "kid": "one", "n": n, "e": e }] }).to_string()
    }
    pub fn claims(&self, name: &str, xuid: u64, key: &SigningKey) -> Value {
        json!({
            "iss": self.issuer, "aud": "api://auth-minecraft-services/multiplayer", "sub": "user", "iat": now(), "exp": now() + 3600,
            "xname": name, "xid": xuid.to_string(), "cpk": public(key), "ipt": "PlayFab", "pfcd": now(),
        })
    }
    pub fn token(&self, header: Value, claims: &Value) -> String {
        use rsa::signature::{SignatureEncoding, Signer};
        let text = format!("{}.{}", b64(header.to_string().as_bytes()), b64(claims.to_string().as_bytes()));
        let s = rsa::pkcs1v15::SigningKey::<rsa::sha2::Sha256>::new(self.key.clone()).sign(text.as_bytes());
        format!("{text}.{}", b64(&s.to_bytes()))
    }
}
/// A public key as Bedrock writes it.
pub fn public(key: &SigningKey) -> String {
    BASE64_STANDARD.encode(key.verifying_key().to_public_key_der().unwrap())
}
pub fn es384(key: &SigningKey, header: Value, content: &[u8]) -> String {
    let text = format!("{}.{}", b64(header.to_string().as_bytes()), b64(content));
    let s: Signature = key.sign(text.as_bytes());
    format!("{text}.{}", b64(&s.to_bytes()))
}

/// Somebody with a phone.
#[derive(Clone)]
pub struct Account {
    pub key: SigningKey,
    /// The first part of the login packet, JSON.
    pub login: String,
    /// The token in it.
    pub token: String,
    pub client: Value,
    /// Signs what the client says about itself; for cheaters another one than `key`.
    pub client_key: SigningKey,
}
impl Account {
    fn build(key: SigningKey, kind: u8, token: String) -> Self {
        let login = json!({ "AuthenticationType": kind, "Token": token, "Certificate": "" }).to_string();
        let client = json!({
            "GameVersion": "26.71", "LanguageCode": "de_DE", "DeviceOS": 1, "DeviceModel": "Test Phone", "CurrentInputMode": 2,
            "ThirdPartyName": "Somebody", "SkinId": "x", "ServerAddress": "example.com:19132",
        });
        Self { client_key: key.clone(), key, login, token, client }
    }
    pub fn real(service: &Service, name: &str, xuid: u64) -> Self {
        let key = SigningKey::random(&mut rand::thread_rng());
        let token = service.token(json!({ "alg": "RS256", "typ": "JWT", "kid": "one" }), &service.claims(name, xuid, &key));
        Self::build(key, 0, token)
    }
    /// With changed claims, still signed by the service.
    pub fn with(service: &Service, change: impl FnOnce(&mut Value)) -> Self {
        let key = SigningKey::random(&mut rand::thread_rng());
        let mut c = service.claims("Mallory", 666, &key);
        change(&mut c);
        Self::build(key, 0, service.token(json!({ "alg": "RS256", "kid": "one" }), &c))
    }
    /// Someone without an Xbox account, who can claim anything.
    pub fn pretender(name: &str, claims: Value) -> Self {
        let key = SigningKey::random(&mut rand::thread_rng());
        let mut c = json!({ "xname": name, "cpk": public(&key), "exp": now() + 3600 });
        claims.as_object().into_iter().flatten().for_each(|(k, v)| c[k] = v.clone());
        let token = es384(&key, json!({ "alg": "ES384" }), c.to_string().as_bytes());
        Self::build(key, 2, token)
    }
    /// The older login: texts that sign each other, as clients without an account send it.
    pub fn old_pretender(name: &str, xuid: &str, links: usize) -> Self {
        let key = SigningKey::random(&mut rand::thread_rng());
        let extra = json!({ "displayName": name, "XUID": xuid, "identity": "00000000-0000-0000-0000-000000000001" });
        let claims = json!({ "extraData": extra, "identityPublicKey": public(&key), "exp": now() + 3600, "nbf": now() - 60 });
        let link = es384(&key, json!({ "alg": "ES384", "x5u": public(&key) }), claims.to_string().as_bytes());
        let mut a = Self::build(key, 0, String::new());
        let certificate = json!({ "chain": vec![link; links] }).to_string();
        a.login = json!({ "AuthenticationType": 0, "Token": "", "Certificate": certificate }).to_string();
        a
    }
    pub(crate) fn client_text(&self) -> String {
        es384(&self.client_key, json!({ "alg": "ES384", "x5u": public(&self.client_key) }), self.client.to_string().as_bytes())
    }
}
