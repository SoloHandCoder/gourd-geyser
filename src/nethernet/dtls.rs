//! DTLS 1.2, the encryption below NetherNet: only the server's half and only one set of methods, which every WebRTC client
//! knows (ECDHE with P-256, ECDSA, AES-128-GCM). See RFC 6347, 5246, 8422, 5288 and 7627.
//!
//! The client must show the certificate whose fingerprint was in its offer. Since the offer is signed with the player's key,
//! this proves who is at the other end.
use crate::auth::rsa_sha256;
use crate::host::{Ms, gcm_open, gcm_seal, random};
use crate::io::{Bad, Reader, Writer};
use hmac::{Hmac, KeyInit, Mac};
use p256::ecdsa::signature::{Signer, Verifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use p256::elliptic_curve::sec1::ToSec1Point;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::rc::Rc;

const VERSION: u16 = 0xfefd;
const SUITE: u16 = 0xc02b;
const P256: u16 = 23;
const ECDSA_SHA256: u16 = 0x0403;
const RSA_SHA256: u16 = 0x0401;
const CHANGE_CIPHER: u8 = 20;
const ALERT: u8 = 21;
const HANDSHAKE: u8 = 22;
const DATA: u8 = 23;
const MAX_MESSAGE: usize = 32 << 10;
const MAX_DATAGRAM: usize = 1200;
const TIMEOUT: Ms = 20_000;

/// The certificate the server shows to all clients. A new one with each start is fine, since the answer vouches for it.
pub struct Certificate {
    der: Vec<u8>,
    key: SigningKey,
}
impl Certificate {
    pub fn new() -> Self {
        let key = loop {
            if let Ok(k) = SigningKey::from_slice(&random::<32>()) {
                break k;
            }
        };
        let seq = |parts: &[&[u8]]| der(0x30, &parts.concat());
        let algorithm = seq(&[&[6, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 2]]);
        let name = seq(&[&der(0x31, &seq(&[&[6, 3, 0x55, 4, 3], &der(0x0c, b"gourd-geyser")]))]);
        let time = seq(&[&der(0x17, b"200101000000Z"), &der(0x17, b"490101000000Z")]);
        let point = key.verifying_key().to_sec1_point(false);
        let curve = seq(&[&[6, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1], &[6, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 3, 1, 7]]);
        let public = seq(&[&curve, &der(3, &[&[0], point.as_bytes()].concat())]);
        let mut serial = random::<9>();
        serial[0] = 1;
        let body = seq(&[&[0xa0, 3, 2, 1, 2], &der(2, &serial), &algorithm, &name, &time, &name, &public]);
        let signature: Signature = key.sign(&body);
        let der = seq(&[&body, &algorithm, &der(3, &[&[0], &signature_der(&signature)[..]].concat())]);
        Self { der, key }
    }
    pub fn fingerprint(&self) -> [u8; 32] {
        Sha256::digest(&self.der).into()
    }
}
/// One thing in the form in which certificates are written: its kind, length and content.
fn der(kind: u8, content: &[u8]) -> Vec<u8> {
    let mut v = vec![kind];
    match content.len() {
        n @ ..=127 => v.push(n as u8),
        n @ ..=255 => v.extend([0x81, n as u8]),
        n => v.extend([0x82, (n >> 8) as u8, n as u8]),
    }
    v.extend_from_slice(content);
    v
}
fn signature_der(s: &Signature) -> Vec<u8> {
    let number = |b: &[u8]| {
        let b = &b[b.iter().position(|b| *b != 0).unwrap_or(b.len() - 1)..];
        der(2, &[if b[0] > 127 { &[0][..] } else { &[] }, b].concat())
    };
    let b = s.to_bytes();
    der(0x30, &[number(&b[..32]), number(&b[32..])].concat())
}
/// Reads one thing: its kind and content.
fn read_der<'a>(r: &mut Reader<'a>) -> Result<(u8, &'a [u8]), Bad> {
    let kind = r.u8()?;
    let size = match r.u8()? {
        n @ ..=127 => n as usize,
        0x81 => r.u8()? as usize,
        0x82 => r.u16_be()? as usize,
        _ => return Err("a certificate is too long"),
    };
    Ok((kind, r.take(size)?))
}
fn read_signature(b: &[u8]) -> Result<Signature, Bad> {
    let (0x30, both) = read_der(&mut Reader(b))? else { return Err("a signature has the wrong form") };
    let mut r = Reader(both);
    let mut out = [0; 64];
    for half in out.chunks_mut(32) {
        let (2, n) = read_der(&mut r)? else { return Err("a signature has the wrong form") };
        let n = &n[n.iter().position(|b| *b != 0).unwrap_or(n.len())..];
        half.get_mut(32usize.wrapping_sub(n.len())..).ok_or("a signature has the wrong form")?.copy_from_slice(n);
    }
    Signature::from_slice(&out).map_err(|_| "a signature has the wrong form")
}
enum ClientKey {
    Ec(VerifyingKey),
    Rsa(Vec<u8>, u64),
}
impl ClientKey {
    /// Finds the key in a certificate.
    fn read(certificate: &[u8]) -> Result<Self, Bad> {
        let (0x30, all) = read_der(&mut Reader(certificate))? else { return Err("the client's certificate has the wrong form") };
        let (0x30, body) = read_der(&mut Reader(all))? else { return Err("the client's certificate has the wrong form") };
        let mut r = Reader(body);
        if r.0.first() == Some(&0xa0) {
            read_der(&mut r)?;
        }
        for _ in 0..5 {
            read_der(&mut r)?; // number, algorithm, issuer, time, name
        }
        let mut r = Reader(read_der(&mut r)?.1);
        read_der(&mut r)?;
        let (3, bits) = read_der(&mut r)? else { return Err("the client's certificate has no key") };
        let key = bits.get(1..).unwrap_or_default();
        if key.len() == 65 {
            return VerifyingKey::from_sec1_bytes(key).map(Self::Ec).map_err(|_| "the key in the client's certificate is wrong");
        }
        let mut r = Reader(read_der(&mut Reader(key))?.1);
        let n = read_der(&mut r)?.1;
        let e = read_der(&mut r)?.1;
        let n = &n[n.iter().position(|b| *b != 0).unwrap_or(0)..];
        if !(256..=1024).contains(&n.len()) || e.len() > 8 {
            return Err("the key in the client's certificate is of an unknown kind");
        }
        Ok(Self::Rsa(n.to_vec(), e.iter().fold(0, |v, b| v << 8 | *b as u64)))
    }
    fn signed(&self, kind: u16, text: &[u8], signature: &[u8]) -> bool {
        match (self, kind) {
            (Self::Ec(k), ECDSA_SHA256) => read_signature(signature).is_ok_and(|s| k.verify(text, &s).is_ok()),
            (Self::Rsa(n, e), RSA_SHA256) => rsa_sha256(n, *e, text, signature),
            _ => false,
        }
    }
}

/// The function that makes keys out of secrets.
fn prf(secret: &[u8], label: &[u8], seed: &[&[u8]], size: usize) -> Vec<u8> {
    let mac = |parts: &[&[u8]]| {
        let mut m = Hmac::<Sha256>::new_from_slice(secret).expect("any length is fine");
        parts.iter().for_each(|p| m.update(p));
        m.finalize().into_bytes()
    };
    let seed = [&[label], seed].concat().concat();
    let mut a = mac(&[&seed]);
    let mut out = vec![];
    while out.len() < size {
        out.extend_from_slice(&mac(&[&a, &seed]));
        a = mac(&[&a]);
    }
    out.truncate(size);
    out
}

/// One connection.
pub struct Dtls {
    certificate: Rc<Certificate>,
    want: [u8; 32],
    started: Ms,
    stage: Stage,
    /// Everything both sides said so far; in the end both prove that they saw the same.
    said: Vec<u8>,
    client_random: [u8; 32],
    server_random: [u8; 32],
    extended_secret: bool,
    exchange: Option<p256::SecretKey>,
    client_key: Option<ClientKey>,
    master: Vec<u8>,
    keys: Option<Keys>,
    parts: BTreeMap<u16, Part>,
    next_in: u16,
    next_out: u16,
    /// Our last messages, to say them again if the client didn't hear them: epoch, kind, content.
    flight: Vec<(u16, u8, Vec<u8>)>,
    say_again: Option<Ms>,
    tries: u32,
    numbers: [u64; 2],
    newest: u64,
    seen: u64,
    out: Vec<Vec<u8>>,
}
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
enum Stage {
    Hello,
    Certificate,
    Key,
    Proof,
    Finished,
    Open,
    Closed,
}
struct Keys {
    client: Vec<u8>,
    server: Vec<u8>,
    client_iv: [u8; 4],
    server_iv: [u8; 4],
}
struct Part {
    kind: u8,
    data: Vec<u8>,
    have: Vec<(usize, usize)>,
}

impl Dtls {
    pub fn new(now: Ms, certificate: Rc<Certificate>, client_fingerprint: [u8; 32]) -> Self {
        Self {
            certificate,
            want: client_fingerprint,
            started: now,
            stage: Stage::Hello,
            said: vec![],
            client_random: [0; 32],
            server_random: random(),
            extended_secret: false,
            exchange: None,
            client_key: None,
            master: vec![],
            keys: None,
            parts: BTreeMap::new(),
            next_in: 0,
            next_out: 0,
            flight: vec![],
            say_again: None,
            tries: 0,
            numbers: [0; 2],
            newest: 0,
            seen: 0,
            out: vec![],
        }
    }
    pub fn is_open(&self) -> bool {
        self.stage == Stage::Open
    }
    pub fn is_closed(&self) -> bool {
        self.stage == Stage::Closed
    }
    /// How far the handshake is, for the debug log.
    pub fn stage(&self) -> String {
        format!("{:?}", self.stage)
    }
    pub fn take_packets(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.out)
    }

    /// A packet came. Gives the decrypted data in it.
    pub fn receive(&mut self, now: Ms, packet: &[u8]) -> Result<Vec<Vec<u8>>, Bad> {
        let mut data = vec![];
        let mut r = Reader(packet);
        while r.left() > 0 {
            let head = r.0;
            let (kind, _version, epoch) = (r.u8()?, r.u16_be()?, r.u16_be()?);
            let number = r.take(6)?.iter().fold(0u64, |n, b| n << 8 | *b as u64);
            let size = r.u16_be()? as usize;
            let mut body = r.take(size)?.to_vec();
            if self.stage == Stage::Closed {
                break;
            }
            match epoch {
                0 if self.stage < Stage::Finished || kind == HANDSHAKE => {}
                1 => {
                    let Some(k) = &self.keys else { continue };
                    if number + 64 <= self.newest || number <= self.newest && self.seen >> (self.newest - number) & 1 == 1 {
                        continue; // someone sends an old packet again
                    }
                    if size < 24 {
                        return Err("an encrypted packet is too short");
                    }
                    let nonce = [&k.client_iv[..], &body[..8]].concat().try_into().unwrap_or_default();
                    let extra = [&head[3..11], &[kind], &head[1..3], &((size - 24) as u16).to_be_bytes()].concat();
                    body = gcm_open(&k.client, nonce, &extra, &body[8..]).ok_or("an encrypted packet doesn't fit the keys")?;
                    if number > self.newest {
                        self.seen = self.seen.checked_shl((number - self.newest) as u32).unwrap_or(0);
                        self.newest = number;
                    }
                    self.seen |= 1 << (self.newest - number);
                }
                _ => continue,
            }
            match (kind, epoch) {
                (HANDSHAKE, _) => self.handshake(now, epoch, &body)?,
                (ALERT, _) if body.len() >= 2 && (body[0] == 2 || body[1] == 0) => {
                    // without encryption anyone could have sent it, but only during the handshake
                    if epoch == 1 || self.stage < Stage::Finished {
                        self.stage = Stage::Closed;
                    }
                }
                (DATA, 1) if self.stage == Stage::Open => data.push(body),
                _ => {}
            }
        }
        Ok(data)
    }
    /// Encrypts data and sends it. Fails silently as long as the connection isn't open.
    pub fn send(&mut self, data: &[u8]) {
        if self.stage == Stage::Open {
            let r = self.record(1, DATA, data);
            self.out.push(r);
        }
    }
    pub fn close(&mut self) {
        if self.keys.is_some() && self.stage != Stage::Closed {
            let r = self.record(1, ALERT, &[1, 0]);
            self.out.push(r);
        }
        self.stage = Stage::Closed;
    }
    pub fn work(&mut self, now: Ms) {
        if self.stage < Stage::Open && now > self.started + TIMEOUT {
            self.close();
        }
        if self.say_again.is_some_and(|t| t <= now) && self.stage < Stage::Open {
            self.tries += 1;
            self.send_flight(now);
        }
    }

    fn record(&mut self, epoch: u16, kind: u8, data: &[u8]) -> Vec<u8> {
        let n = &mut self.numbers[epoch as usize];
        let number = (epoch as u64) << 48 | *n;
        *n += 1;
        let mut w = Writer::new();
        w.u8(kind).u16_be(VERSION).u64_be(number);
        match (&self.keys, epoch) {
            (Some(k), 1) => {
                let nonce = [&k.server_iv[..], &number.to_be_bytes()].concat().try_into().unwrap_or_default();
                let extra = [&number.to_be_bytes()[..], &[kind], &VERSION.to_be_bytes(), &(data.len() as u16).to_be_bytes()].concat();
                let body = gcm_seal(&k.server, nonce, &extra, data).unwrap_or_default();
                w.u16_be(body.len() as u16 + 8).u64_be(number).bytes(&body);
            }
            _ => _ = w.u16_be(data.len() as u16).bytes(data),
        }
        w.0
    }
    fn send_flight(&mut self, now: Ms) {
        let mut packet = vec![];
        for (epoch, kind, data) in self.flight.clone() {
            let r = self.record(epoch, kind, &data);
            if !packet.is_empty() && packet.len() + r.len() > MAX_DATAGRAM {
                self.out.push(std::mem::take(&mut packet));
            }
            packet.extend(r);
        }
        if packet.is_empty() {
            return;
        }
        self.out.push(packet);
        self.say_again = Some(now + (500 << self.tries.min(4)));
    }
    /// A handshake message of ours: remembered, and ready to be sent.
    fn say(&mut self, epoch: u16, kind: u8, content: &[u8]) {
        let mut w = Writer::new();
        let size = &(content.len() as u32).to_be_bytes()[1..];
        w.u8(kind).bytes(size).u16_be(self.next_out).bytes(&[0; 3]).bytes(size).bytes(content);
        self.next_out += 1;
        self.said.extend_from_slice(&w.0);
        self.flight.push((epoch, HANDSHAKE, w.0));
    }

    /// Parts of handshake messages. They can be split, come twice and in any order.
    fn handshake(&mut self, now: Ms, epoch: u16, body: &[u8]) -> Result<(), Bad> {
        let mut r = Reader(body);
        while r.left() > 0 {
            let u24 = |r: &mut Reader| Ok::<_, Bad>(r.take(3)?.iter().fold(0, |n, b| n << 8 | *b as usize));
            let kind = r.u8()?;
            let size = u24(&mut r)?;
            let number = r.u16_be()?;
            let (from, n) = (u24(&mut r)?, u24(&mut r)?);
            let data = r.take(n)?;
            if number < self.next_in {
                // It didn't hear our answer. Not for every part, or few bytes would bring many.
                if from == 0 && self.say_again.is_none_or(|t| t < now + (500 << self.tries.min(4)) - 50) && self.tries < 12 {
                    self.tries += 1;
                    self.send_flight(now);
                }
                continue;
            }
            if size > MAX_MESSAGE || from + n > size || number > self.next_in + 8 || epoch == 0 && self.stage >= Stage::Finished {
                return Err("a handshake message makes no sense");
            }
            let p = self.parts.entry(number).or_insert_with(|| Part { kind, data: vec![0; size], have: vec![] });
            if p.kind != kind || p.data.len() != size || p.have.len() > 200 {
                return Err("a handshake message makes no sense");
            }
            p.data[from..from + n].copy_from_slice(data);
            p.have.push((from, from + n));
            while let Some(p) = self.parts.get_mut(&self.next_in) {
                p.have.sort_unstable();
                let done = p.have.iter().fold(0, |done, (a, b)| if *a <= done { done.max(*b) } else { done });
                if done < p.data.len() {
                    break;
                }
                let Some(p) = self.parts.remove(&self.next_in) else { break };
                self.next_in += 1;
                self.message(now, epoch, p.kind, &p.data)?;
            }
        }
        Ok(())
    }
    /// A complete message of the client, in the right order.
    fn message(&mut self, now: Ms, epoch: u16, kind: u8, m: &[u8]) -> Result<(), Bad> {
        let before = self.said.len();
        let mut w = Writer::new();
        let size = &(m.len() as u32).to_be_bytes()[1..];
        w.u8(kind).bytes(size).u16_be(self.next_in - 1).bytes(&[0; 3]).bytes(size).bytes(m);
        self.said.extend_from_slice(&w.0);
        let mut r = Reader(m);
        match (self.stage, kind) {
            (Stage::Hello, 1) => {
                self.hello(m)?;
                self.stage = Stage::Certificate;
                self.send_flight(now);
            }
            (Stage::Certificate, 11) => {
                r.take(3)?;
                let size = r.take(3)?.iter().fold(0, |n, b| n << 8 | *b as usize);
                let certificate = r.take(size)?;
                if <[u8; 32]>::from(Sha256::digest(certificate)) != self.want {
                    return Err("the client's certificate isn't the one in its offer");
                }
                self.client_key = Some(ClientKey::read(certificate)?);
                self.stage = Stage::Key;
            }
            (Stage::Key, 16) => {
                let size = r.u8()? as usize;
                let public = p256::PublicKey::from_sec1_bytes(r.take(size)?).map_err(|_| "the client's key isn't on the curve")?;
                let secret = self.exchange.take().ok_or("a key came twice")?;
                let shared = p256::ecdh::diffie_hellman(secret.to_nonzero_scalar(), public.as_affine());
                let shared = shared.raw_secret_bytes();
                let (c, s) = (self.client_random, self.server_random);
                self.master = if self.extended_secret {
                    prf(shared, b"extended master secret", &[&Sha256::digest(&self.said)], 48)
                } else {
                    prf(shared, b"master secret", &[&c, &s], 48)
                };
                let k = prf(&self.master, b"key expansion", &[&s, &c], 40);
                let iv = |i: usize| k[i..i + 4].try_into().unwrap_or_default();
                self.keys = Some(Keys { client: k[..16].into(), server: k[16..32].into(), client_iv: iv(32), server_iv: iv(36) });
                self.stage = Stage::Proof;
            }
            (Stage::Proof, 15) => {
                let (kind, size) = (r.u16_be()?, r.u16_be()? as usize);
                let signature = r.take(size)?;
                if !self.client_key.as_ref().is_some_and(|k| k.signed(kind, &self.said[..before], signature)) {
                    return Err("the client can't prove that the certificate is its own");
                }
                self.stage = Stage::Finished;
            }
            (Stage::Finished, 20) if epoch == 1 => {
                if m != prf(&self.master, b"client finished", &[&Sha256::digest(&self.said[..before])], 12) {
                    return Err("both sides saw a different handshake");
                }
                let proof = prf(&self.master, b"server finished", &[&Sha256::digest(&self.said)], 12);
                self.flight = vec![(0, CHANGE_CIPHER, vec![1])];
                self.tries = 0;
                self.say(1, 20, &proof);
                self.stage = Stage::Open;
                self.send_flight(now);
                self.said = vec![];
            }
            _ => return Err("a handshake message came at the wrong time"),
        }
        Ok(())
    }
    fn hello(&mut self, m: &[u8]) -> Result<(), Bad> {
        let mut r = Reader(m);
        r.u16_be()?;
        self.client_random = r.take(32)?.try_into().unwrap_or_default();
        for _ in 0..2 {
            let n = r.u8()? as usize; // old session, cookie
            r.take(n)?;
        }
        let n = r.u16_be()? as usize;
        let suites = r.take(n)?;
        let has = |list: &[u8], v: u16| list.chunks_exact(2).any(|c| c == v.to_be_bytes());
        if !has(suites, SUITE) {
            return Err("the client doesn't know the encryption ECDHE-ECDSA-AES128-GCM-SHA256");
        }
        let n = r.u8()? as usize;
        r.take(n)?;
        let mut renegotiation = has(suites, 0x00ff);
        let (mut points, mut srtp) = (false, None);
        let mut dtls12 = m[..2] == VERSION.to_be_bytes();
        if r.left() > 0 {
            let n = r.u16_be()? as usize;
            let mut e = Reader(r.take(n)?);
            while e.left() > 0 {
                let (kind, n) = (e.u16_be()?, e.u16_be()? as usize);
                let v = e.take(n)?;
                match kind {
                    10 if !has(v.get(2..).unwrap_or_default(), P256) => return Err("the client doesn't know the curve P-256"),
                    11 => points = true,
                    // for sound and pictures, which nobody sends; but some libraries insist on an answer
                    14 => srtp = v.get(2..4),
                    23 => self.extended_secret = true,
                    43 => dtls12 = has(v.get(1..).unwrap_or_default(), VERSION),
                    0xff01 => renegotiation = true,
                    _ => {}
                }
            }
        }
        if !dtls12 {
            return Err("the client doesn't know DTLS 1.2");
        }

        let mut e = Writer::new();
        if renegotiation {
            e.u16_be(0xff01).u16_be(1).u8(0);
        }
        if points {
            e.u16_be(11).u16_be(2).u8(1).u8(0);
        }
        if self.extended_secret {
            e.u16_be(23).u16_be(0);
        }
        if let Some(profile) = srtp {
            e.u16_be(14).u16_be(5).u16_be(2).bytes(profile).u8(0);
        }
        let mut w = Writer::new();
        w.u16_be(VERSION).bytes(&self.server_random).u8(0).u16_be(SUITE).u8(0).u16_be(e.0.len() as u16).bytes(&e.0);
        self.say(0, 2, &w.0);

        let c = self.certificate.clone();
        let size = |n: usize| (n as u32).to_be_bytes()[1..].to_vec();
        self.say(0, 11, &[&size(c.der.len() + 3)[..], &size(c.der.len()), &c.der].concat());

        let secret = loop {
            if let Ok(s) = p256::SecretKey::from_slice(&random::<32>()) {
                break s;
            }
        };
        let mut w = Writer::new();
        w.u8(3).u16_be(P256).u8(65).bytes(secret.public_key().as_affine().to_sec1_point(false).as_bytes());
        self.exchange = Some(secret);
        let text = [&self.client_random[..], &self.server_random, &w.0].concat();
        let signature: Signature = c.key.sign(&text);
        let signature = signature_der(&signature);
        w.u16_be(ECDSA_SHA256).u16_be(signature.len() as u16).bytes(&signature);
        self.say(0, 12, &w.0);

        let mut w = Writer::new();
        w.u8(2).bytes(&[64, 1]).u16_be(4).u16_be(ECDSA_SHA256).u16_be(RSA_SHA256).u16_be(0);
        self.say(0, 13, &w.0);
        self.say(0, 14, &[]);
        Ok(())
    }
}
