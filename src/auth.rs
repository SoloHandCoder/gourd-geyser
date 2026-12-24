//! Who is it? Xbox logins are texts signed by Microsoft ("JWT"); this checks them.
use crate::host::random;
use crypto_bigint::{BoxedUint, Odd, modular::BoxedMontyForm, modular::BoxedMontyParams};
use p384::ecdsa::signature::{Signer, Verifier};
use p384::ecdsa::{Signature, SigningKey, VerifyingKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fmt::Display;

/// The key with which Mojang signs logins of the older kind.
const MOJANG: &str = "MHYwEAYHKoZIzj0CAQYFK4EEACIDYgAECRXueJeTDqNRRgJi/vlRufByu/2G0i2Ebt6YMar5QX/R0DIIyrJMcUpruK4QveTfJSTp3Shlq4Gk34cD/4GUWwkv0DVuzeuB+tXija7HBxii03NHDbPAD0AKnLr2wdAp";
/// Where to ask for the address of Microsoft's keys.
pub const DISCOVERY: &str = "https://client.discovery.minecraft-services.net/api/v1.0/discovery/MinecraftPE/builds/1.0.0.0";
pub const DISCOVERY_HOST: &str = "client.discovery.minecraft-services.net:443";
pub const AUTH_HOST: &str = "authorization.franchise.minecraft-services.net:443";
const AUDIENCE: &str = "api://auth-minecraft-services/multiplayer";
/// Clocks are never exactly right.
const CLOCK_ERROR: u64 = 60;
const MAX_TOKEN: usize = 128 << 10;

/// Why a login isn't accepted.
pub type Refused = String;
fn no<T>(why: impl Display) -> Result<T, Refused> {
    Err(why.to_string())
}

// ---- base64 ----

const URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
/// Without padding, for JWTs.
pub fn base64_url(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len() * 4 / 3 + 3);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(URL[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}
pub fn base64(data: &[u8]) -> String {
    let mut s = base64_url(data).replace('-', "+").replace('_', "/");
    while s.len() % 4 > 0 {
        s.push('=');
    }
    s
}
/// Reads both kinds of base64.
pub fn from_base64(s: &str) -> Option<Vec<u8>> {
    let s = s.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for c in s.chunks(4) {
        let mut n = 0u32;
        for i in 0..4 {
            let v = match c.get(i) {
                Some(b @ b'A'..=b'Z') => b - b'A',
                Some(b @ b'a'..=b'z') => b - b'a' + 26,
                Some(b @ b'0'..=b'9') => b - b'0' + 52,
                Some(b'+' | b'-') => 62,
                Some(b'/' | b'_') => 63,
                None if i > 1 => 0,
                _ => return None,
            };
            n = n << 6 | v as u32;
        }
        out.extend_from_slice(&n.to_be_bytes()[1..c.len()]);
    }
    Some(out)
}

// ---- keys on the curve P-384 ----

/// What stands before the numbers of such a key in its usual form.
const KEY_START: [u8; 23] = [0x30, 0x76, 0x30, 0x10, 6, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1, 6, 5, 0x2b, 0x81, 4, 0, 0x22, 3, 0x62, 0];
/// A public key, as the point 0x04 x y.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key(pub [u8; 97]);
impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Key({})", &self.text()[31..47])
    }
}
impl Key {
    pub fn read(text: &str) -> Result<Self, Refused> {
        let der = from_base64(text).ok_or("a key isn't base64")?;
        let point = der.strip_prefix(&KEY_START).ok_or("a key isn't on the curve P-384")?;
        let k = Self(point.try_into().map_err(|_| "a key has the wrong length")?);
        k.verifier()?;
        Ok(k)
    }
    pub fn text(&self) -> String {
        base64(&[&KEY_START[..], &self.0].concat())
    }
    fn verifier(&self) -> Result<VerifyingKey, Refused> {
        VerifyingKey::from_sec1_bytes(&self.0).map_err(|_| "a key isn't a point on the curve".into())
    }
    fn signed(&self, text: &[u8], signature: &[u8]) -> bool {
        let (Ok(v), Ok(s)) = (self.verifier(), Signature::from_slice(signature)) else { return false };
        v.verify(text, &s).is_ok()
    }
}
/// A key with its secret half.
#[derive(Clone)]
pub struct Secret(SigningKey);
impl Secret {
    pub fn new() -> Self {
        loop {
            // a random number is only useless if it's 0 or larger than the curve, which practically never happens
            if let Some(s) = Self::from_bytes(&random::<48>()) {
                return s;
            }
        }
    }
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        SigningKey::from_slice(b).ok().map(Self)
    }
    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.to_bytes().to_vec()
    }
    pub fn public(&self) -> Key {
        let p = self.0.verifying_key().to_sec1_point(false);
        Key(p.as_bytes().try_into().expect("a P-384 point has 97 bytes"))
    }
    /// A JWT with this content.
    pub fn sign(&self, header: &Value, content: &str) -> String {
        let text = format!("{}.{}", base64_url(header.to_string().as_bytes()), base64_url(content.as_bytes()));
        let s: Signature = self.0.sign(text.as_bytes());
        format!("{text}.{}", base64_url(&s.to_bytes()))
    }
    /// The number that only the two owners of these keys can find out.
    pub fn shared(&self, other: &Key) -> Result<Vec<u8>, Refused> {
        let other = p384::PublicKey::from_sec1_bytes(&other.0).map_err(|_| "a key isn't a point on the curve")?;
        Ok(p384::ecdh::diffie_hellman(self.0.as_nonzero_scalar(), other.as_affine()).raw_secret_bytes().to_vec())
    }
}

// ---- signed texts ----

struct Jwt<'a> {
    header: Value,
    content: Value,
    signed: &'a str,
    signature: Vec<u8>,
}
impl<'a> Jwt<'a> {
    fn read(text: &'a str, max: usize) -> Result<Self, Refused> {
        if text.len() > max {
            return no("a signed text is too long");
        }
        let (signed, signature) = text.rsplit_once('.').ok_or("a signed text has no signature")?;
        let (header, content) = signed.split_once('.').ok_or("a signed text has no content")?;
        if header.len() > 4096 {
            return no("the header of a signed text is too long");
        }
        let json = |part: &str| -> Option<Value> { serde_json::from_slice(&from_base64(part)?).ok().filter(Value::is_object) };
        Ok(Self {
            header: json(header).ok_or("the header of a signed text isn't JSON")?,
            content: json(content).ok_or("a signed text isn't JSON")?,
            signed,
            signature: from_base64(signature).ok_or("a signature isn't base64")?,
        })
    }
    /// Never trusts the header about how to check: only this one kind of signature counts.
    fn check(&self, key: &Key) -> Result<(), Refused> {
        if self.header["alg"] != "ES384" || !key.signed(self.signed.as_bytes(), &self.signature) {
            return no("a signature is wrong");
        }
        Ok(())
    }
    fn text(&self, name: &str) -> Option<&str> {
        self.content[name].as_str().filter(|s| !s.is_empty())
    }
    fn valid_now(&self, now: u64) -> Result<(), Refused> {
        let time = |n: &str| self.content[n].as_f64();
        let end = time("exp").ok_or("the login has no end date")?;
        if end + CLOCK_ERROR as f64 <= now as f64 {
            return no("the login is too old. Is the clock of the server right?");
        }
        if time("nbf").is_some_and(|t| t > (now + CLOCK_ERROR) as f64) {
            return no("the login is from the future. Is the clock of the server right?");
        }
        Ok(())
    }
}

// ---- Microsoft's keys ----

#[derive(Clone, Debug)]
struct RsaKey {
    id: String,
    n: Vec<u8>,
    e: u64,
}
/// The keys with which Microsoft signs logins today.
#[derive(Clone, Debug, Default)]
pub struct ServiceKeys {
    issuer: String,
    keys: Vec<RsaKey>,
}
/// The address of the login service in the answer to [`DISCOVERY`].
pub fn service_address(discovery: &str) -> Option<String> {
    let v: Value = serde_json::from_str(discovery).ok()?;
    Some(v["result"]["serviceEnvironments"]["auth"]["prod"]["serviceUri"].as_str()?.trim_end_matches('/').to_owned())
}
/// The address of the keys, and the name of the one who signs.
pub fn key_address(configuration: &str) -> Option<(String, String)> {
    let v: Value = serde_json::from_str(configuration).ok()?;
    Some((v["jwks_uri"].as_str()?.to_owned(), v["issuer"].as_str()?.to_owned()))
}
impl ServiceKeys {
    pub fn read(issuer: &str, jwks: &str) -> Option<Self> {
        let v: Value = serde_json::from_str(jwks).ok()?;
        let key = |k: &Value| {
            let e = from_base64(k["e"].as_str()?)?;
            let n = from_base64(k["n"].as_str()?)?;
            (k["kty"] == "RSA" && e.len() <= 8 && (256..=1024).contains(&n.len())).then(|| RsaKey {
                id: k["kid"].as_str().unwrap_or_default().into(),
                e: e.iter().fold(0, |v, b| v << 8 | *b as u64),
                n,
            })
        };
        let keys: Vec<_> = v["keys"].as_array()?.iter().filter_map(key).collect();
        (!keys.is_empty() && !issuer.is_empty()).then(|| Self { issuer: issuer.into(), keys })
    }
    pub fn known(&self, token: &str) -> bool {
        Jwt::read(token, MAX_TOKEN).is_ok_and(|j| self.key(&j).is_some())
    }
    fn key(&self, j: &Jwt) -> Option<&RsaKey> {
        let id = j.header["kid"].as_str().unwrap_or_default();
        self.keys.iter().find(|k| k.id == id)
    }
}
/// Checks an RSA signature of the kind RS256.
pub fn rsa_sha256(n: &[u8], e: u64, text: &[u8], signature: &[u8]) -> bool {
    const HASH_START: [u8; 19] = [0x30, 0x31, 0x30, 0x0d, 6, 9, 0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 1, 5, 0, 4, 0x20];
    let bits = n.len() as u32 * 8;
    let numbers = (BoxedUint::from_be_slice(n, bits), BoxedUint::from_be_slice(signature, bits));
    let (Ok(modulus), Ok(s)) = numbers else { return false };
    if signature.len() != n.len() || s >= modulus || e < 3 || e & 1 == 0 {
        return false;
    }
    let Some(odd): Option<Odd<BoxedUint>> = Odd::new(modulus).into_option() else { return false };
    let base = BoxedMontyForm::new(s, &BoxedMontyParams::new_vartime(odd));
    let mut power = base.clone();
    for bit in (0..63 - e.leading_zeros()).rev() {
        power = power.square();
        if e >> bit & 1 == 1 {
            power = power.mul(&base);
        }
    }
    let got = power.retrieve().to_be_bytes();
    let mut want = vec![0, 1];
    want.resize(n.len() - 32 - HASH_START.len() - 1, 255);
    want.push(0);
    want.extend_from_slice(&HASH_START);
    want.extend_from_slice(&Sha256::digest(text));
    got[..] == want[..]
}

// ---- logins ----

/// What we know about a player.
#[derive(Clone, Debug, PartialEq)]
pub struct Identity {
    pub name: String,
    /// The number of the Xbox account. Only there if Microsoft confirmed it.
    pub xuid: Option<u64>,
    /// The key with which the client signs everything else it says about itself.
    pub key: Key,
}
fn xuid(text: Option<&str>) -> Result<u64, Refused> {
    let n = text.and_then(|t| t.parse().ok()).filter(|n| (1..1 << 63).contains(n));
    n.ok_or("the login has no valid Xbox number".into())
}
/// Checks a token that Microsoft's login service gave to the client.
pub fn check_token(token: &str, keys: &ServiceKeys, now: u64) -> Result<Identity, Refused> {
    let j = Jwt::read(token, MAX_TOKEN)?;
    let key = keys.key(&j).ok_or("the login is signed with a key that Microsoft doesn't list")?;
    if j.header["alg"] != "RS256" || !rsa_sha256(&key.n, key.e, j.signed.as_bytes(), &j.signature) {
        return no("the signature of the login is wrong");
    }
    if j.text("iss") != Some(&keys.issuer) {
        return no("the login is from another service");
    }
    let audience = match &j.content["aud"] {
        Value::Array(l) => l.iter().any(|a| a == AUDIENCE),
        a => a == AUDIENCE,
    };
    if !audience {
        return no("the login is for something else");
    }
    j.text("sub").ok_or("the login is for nobody")?;
    j.valid_now(now)?;
    let name = j.text("xname").ok_or("the login has no name")?.into();
    Ok(Identity { name, xuid: Some(xuid(j.text("xid"))?), key: Key::read(j.text("cpk").ok_or("the login has no key")?)? })
}
/// Checks the older kind of login, three texts of which each has the key for the next.
fn check_chain(chain: &[&str], now: u64) -> Result<Identity, Refused> {
    let [_, _, _] = chain else { return no("the login isn't signed by Microsoft") };
    let mut key: Option<Key> = None;
    let mut last = None;
    for (i, text) in chain.iter().enumerate() {
        let j = Jwt::read(text, MAX_TOKEN)?;
        let own = Key::read(j.header["x5u"].as_str().unwrap_or_default())?;
        if key.is_some_and(|k| k != own) || i == 1 && own != Key::read(MOJANG)? {
            return no("the login isn't signed by Microsoft");
        }
        j.check(&own)?;
        if i > 0 {
            j.valid_now(now)?;
        }
        key = Some(Key::read(j.text("identityPublicKey").ok_or("the login has no key")?)?);
        last = Some(j);
    }
    let (Some(key), Some(j)) = (key, last) else { return no("the login is empty") };
    let extra = &j.content["extraData"];
    let name = extra["displayName"].as_str().filter(|n| !n.is_empty()).ok_or("the login has no name")?.into();
    Ok(Identity { name, xuid: Some(xuid(extra["XUID"].as_str())?), key })
}
/// Someone who only claims to be someone. The name comes with "unverified" all the way, see [`Identity::xuid`].
fn unverified(auth: &Value) -> Result<Identity, Refused> {
    let certificate: Value = serde_json::from_str(auth["Certificate"].as_str().unwrap_or("{}")).unwrap_or_default();
    let chain = certificate["chain"].as_array().and_then(|c| c.last()).and_then(Value::as_str);
    let (key, name) = if let Some(token) = auth["Token"].as_str().filter(|t| !t.is_empty()) {
        let j = Jwt::read(token, MAX_TOKEN)?;
        (j.text("cpk").map(str::to_owned), j.text("xname").map(str::to_owned))
    } else {
        let j = Jwt::read(chain.ok_or("the login is empty")?, MAX_TOKEN)?;
        (j.text("identityPublicKey").map(str::to_owned), j.content["extraData"]["displayName"].as_str().map(str::to_owned))
    };
    let name = name.filter(|n| !n.is_empty()).ok_or("the login has no name")?;
    Ok(Identity { name, xuid: None, key: Key::read(&key.ok_or("the login has no key")?)? })
}

/// Checks the two parts of a login packet: who it is, and what the client says about itself (skin, language, version).
/// With `verify` off, everyone may claim to be anyone, but never gets an Xbox number.
pub fn check_login(auth: &str, client: &str, keys: Option<&ServiceKeys>, verify: bool, now: u64) -> Result<(Identity, Value), Refused> {
    if auth.len() > MAX_TOKEN {
        return no("the login is too long");
    }
    let a: Value = serde_json::from_str(auth).map_err(|_| "the login isn't JSON")?;
    if a["AuthenticationType"] == 1 {
        return no("split screen guests can't join");
    }
    let token = a["Token"].as_str().filter(|t| !t.is_empty());
    let checked = match (token, keys) {
        (Some(t), Some(keys)) if a["AuthenticationType"] == 0 => check_token(t, keys, now),
        (Some(_), None) if a["AuthenticationType"] == 0 => no(NO_KEYS),
        (Some(_), _) => no("the login isn't signed by Microsoft"),
        (None, _) => {
            let certificate: Value = serde_json::from_str(a["Certificate"].as_str().unwrap_or_default()).unwrap_or_default();
            let chain: Vec<_> = certificate["chain"].as_array().into_iter().flatten().filter_map(Value::as_str).take(4).collect();
            check_chain(&chain, now)
        }
    };
    let who = match checked {
        Err(_) if !verify => unverified(&a)?,
        c => c?,
    };
    let j = Jwt::read(client, 10 << 20)?;
    j.check(&who.key).map_err(|_| "what the client says about itself isn't signed with its key")?;
    Ok((who, j.content))
}
/// The reason when Microsoft's keys couldn't be loaded.
pub const NO_KEYS: &str = "Microsoft's keys to check logins aren't loaded";

// ---- identities of NetherNet connections ----

fn fingerprints(sdp: &str) -> Option<String> {
    let mut list = vec![];
    for l in sdp.lines() {
        if let Some(f) = l.strip_prefix("a=fingerprint:") {
            let (kind, digest) = f.trim().split_once(' ')?;
            let plain = |s: &str| s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b':');
            if !plain(kind) || !plain(digest) {
                return None;
            }
            list.push(format!(r#"{{"algorithm":"{kind}","digest":"{digest}"}}"#));
        }
    }
    (!list.is_empty()).then(|| format!(r#"{{"fingerprint":[{}]}}"#, list.join(",")))
}
/// Checks who sent an offer for a NetherNet connection, and that nobody changed the fingerprints in it on the way.
pub fn check_offer(sdp: &str, keys: Option<&ServiceKeys>, verify: bool, now: u64) -> Result<Identity, Refused> {
    let line = sdp.lines().find_map(|l| l.strip_prefix("a=identity:")).ok_or("the client didn't say who it is")?;
    let envelope: Value = from_base64(line.trim()).and_then(|b| serde_json::from_slice(&b).ok()).ok_or("the identity isn't JSON")?;
    let assertion: Value = envelope["assertion"].as_str().and_then(|a| serde_json::from_str(a).ok()).ok_or("the identity has no assertion")?;
    let token = assertion["token"].as_str().ok_or("the identity has no token")?;
    let who = match keys.ok_or(NO_KEYS.to_string()).and_then(|k| check_token(token, k, now)) {
        Err(_) if !verify => unverified(&json!({ "Token": token }))?,
        w => w?,
    };
    let (head, signature) = assertion["fingerprints"].as_str().and_then(|f| f.split_once("..")).ok_or("the fingerprints aren't signed")?;
    let header: Value = from_base64(head).and_then(|b| serde_json::from_slice(&b).ok()).ok_or("the fingerprints aren't signed")?;
    let text = format!("{head}.{}", base64_url(fingerprints(sdp).ok_or("the offer has no fingerprint")?.as_bytes()));
    if header["alg"] != "ES384" || !who.key.signed(text.as_bytes(), &from_base64(signature).unwrap_or_default()) {
        return no("the signature of the fingerprints is wrong");
    }
    Ok(who)
}
/// The `a=identity` line for our own answer: with it, clients recognise this server again.
pub fn server_identity(sdp: &str, secret: &Secret, name: &str, now: u64) -> String {
    let key = secret.public();
    let header = json!({ "alg": "ES384", "x5u": key.text() });
    let jwk = json!({ "kty": "EC", "crv": "P-384", "x": base64_url(&key.0[1..49]), "y": base64_url(&key.0[49..]) });
    let token = secret.sign(&header, &json!({ "cpk": jwk, "iss": name, "iat": now, "exp": now + 86400 }).to_string());
    let signed = secret.sign(&json!({ "alg": "ES384" }), &fingerprints(sdp).unwrap_or_default());
    let mut parts = signed.split('.');
    let (head, signature) = (parts.next().unwrap_or_default(), parts.next_back().unwrap_or_default());
    let assertion = json!({ "token": token, "fingerprints": format!("{head}..{signature}") }).to_string();
    base64(json!({ "idp": { "domain": name, "protocol": "default" }, "assertion": assertion }).to_string().as_bytes())
}
