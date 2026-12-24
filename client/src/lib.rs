//! A Bedrock client for tests. It doesn't draw anything, but it reads and checks all that the server sends.
//!
//! It shares no code with the plugin and uses other libraries, so that a mistake there isn't made here again. What it knows
//! comes from public descriptions of the protocol; see `docs/testing.md`.
pub mod account;
pub mod bytes;
pub mod rak;
pub mod web;
pub mod world;

use account::{Account, un64};
use aes::cipher::{KeyIvInit, StreamCipher};
use bytes::{In, Out};
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::SocketAddr;

type Aes = ctr::Ctr128BE<aes::Aes256>;

pub enum Way {
    Rak(rak::Rak),
    Web(Box<web::Web>),
}
struct Crypt {
    key: Vec<u8>,
    down: Aes,
    up: Aes,
    counts: [u64; 2],
}
pub struct Client {
    pub way: Way,
    pub account: Account,
    pub protocol: u32,
    compress: bool,
    crypt: Option<Crypt>,
    /// Packets nobody looked at yet.
    pub inbox: VecDeque<(u32, Vec<u8>)>,
    /// Goes through the login by itself, up to the packet with this number.
    pub auto: bool,
    /// What the server said when it threw us out.
    pub bye: Option<String>,
    /// It uses a login that isn't its own, so it can't read encrypted answers.
    pub thief: bool,
    /// Every packet that came: number and content.
    pub seen: Vec<(u32, Vec<u8>)>,
    /// All packets that it sent.
    pub sent: Vec<(u32, Vec<u8>)>,
    out: Vec<u8>,
}
impl Client {
    pub fn new(way: Way, account: Account, protocol: u32) -> Self {
        let mut c = Self {
            way,
            account,
            protocol,
            compress: false,
            crypt: None,
            inbox: VecDeque::new(),
            auto: true,
            bye: None,
            thief: false,
            seen: vec![],
            sent: vec![],
            out: vec![],
        };
        c.send(193, Out::default().raw(&protocol.to_be_bytes()));
        c.flush();
        c
    }
    pub fn rak(account: Account, protocol: u32) -> Self {
        Self::new(Way::Rak(Default::default()), account, protocol)
    }
    pub fn web(here: SocketAddr, account: Account, protocol: u32) -> Self {
        Self::new(Way::Web(Box::new(web::Web::new(here, &account))), account, protocol)
    }
    pub fn is_closed(&self) -> bool {
        match &self.way {
            Way::Rak(r) => r.closed,
            Way::Web(w) => w.closed,
        }
    }
    pub fn start_compression(&mut self) {
        self.compress = true;
    }
    /// Packets collect until [`flush`](Self::flush) or the next [`tick`](Self::tick).
    pub fn send(&mut self, id: u32, content: Out) {
        self.sent.push((id, content.0.clone()));
        let p = Out::default().num(id as u64).raw(&content.0).0;
        self.out = Out(std::mem::take(&mut self.out)).blob(&p).0;
    }
    pub fn flush(&mut self) {
        if self.out.is_empty() {
            return;
        }
        let mut m = std::mem::take(&mut self.out);
        if self.compress {
            m = if m.len() > 100 {
                let mut e = DeflateEncoder::new(vec![0], Compression::default());
                e.write_all(&m).unwrap();
                e.finish().unwrap()
            } else {
                [&[0xff], &m[..]].concat()
            };
        }
        if let Some(c) = &mut self.crypt {
            let sum = Sha256::digest([&c.counts[0].to_le_bytes()[..], &m, &c.key].concat());
            m.extend(&sum[..8]);
            c.up.apply_keystream(&mut m);
            c.counts[0] += 1;
        }
        self.raw(&m);
    }
    /// Sends a message as it is.
    pub fn raw(&mut self, m: &[u8]) {
        match &mut self.way {
            Way::Rak(r) => r.send(m),
            Way::Web(w) => w.send(m),
        }
    }
    pub fn receive(&mut self, from: SocketAddr, data: &[u8]) {
        match &mut self.way {
            Way::Rak(r) => r.receive(data),
            Way::Web(w) => w.receive(from, data),
        }
    }
    /// Does what is due. Gives the UDP packets to send.
    pub fn tick(&mut self, server: SocketAddr) -> Vec<(SocketAddr, Vec<u8>)> {
        loop {
            let m = match &mut self.way {
                Way::Rak(r) => r.messages.pop_front(),
                Way::Web(w) => w.messages.pop_front(),
            };
            let Some(m) = m else { break };
            self.message(m);
        }
        self.flush();
        match &mut self.way {
            Way::Rak(r) => {
                r.tick();
                r.out.drain(..).map(|d| (server, d)).collect()
            }
            Way::Web(w) => {
                w.tick();
                std::mem::take(&mut w.out)
            }
        }
    }
    fn message(&mut self, mut m: Vec<u8>) {
        if let Some(c) = &mut self.crypt {
            c.down.apply_keystream(&mut m);
            let sum = m.split_off(m.len() - 8);
            let want = Sha256::digest([&c.counts[1].to_le_bytes()[..], &m, &c.key].concat());
            if self.thief && sum != want[..8] {
                self.bye = Some("unreadable".into());
                return;
            }
            assert_eq!(sum, want[..8], "the checksum is wrong");
            c.counts[1] += 1;
        }
        if self.compress {
            m = match m[0] {
                0xff => m[1..].to_vec(),
                0 => {
                    let mut all = vec![];
                    DeflateDecoder::new(&m[1..]).read_to_end(&mut all).unwrap();
                    all
                }
                x if self.thief => {
                    self.bye = Some(format!("unreadable ({x})"));
                    return;
                }
                x => panic!("compression {x}"),
            };
        }
        let mut r = In::new(&m);
        while r.at < m.len() {
            let mut p = In::new(r.blob());
            let id = p.num() as u32;
            let body = p.rest().to_vec();
            self.seen.push((id, body.clone()));
            if !self.auto || !self.login_step(id, &body) {
                self.inbox.push_back((id, body));
            }
        }
    }
    pub fn login_packet(&self) -> Out {
        let (a, b) = (&self.account.login, self.account.client_text());
        let request = Out::default().int(a.len() as i32).raw(a.as_bytes()).int(b.len() as i32).raw(b.as_bytes());
        Out::default().raw(&self.protocol.to_be_bytes()).blob(&request.0)
    }
    fn login_step(&mut self, id: u32, body: &[u8]) -> bool {
        let mut r = In::new(body);
        match id {
            143 => {
                // threshold, zlib, no throttling
                r.short();
                r.is(In::short, 0);
                r.yes();
                r.byte();
                r.float();
                if self.protocol >= 2259 {
                    r.byte();
                }
                r.end();
                self.compress = true;
                let p = self.login_packet();
                self.send(1, p);
            }
            3 => {
                assert!(matches!(self.way, Way::Rak(_)), "NetherNet needs no encryption of its own");
                let text = r.text();
                r.end();
                self.handshake(&text);
                self.send(4, Out::default());
            }
            6 => self.packs(3),
            7 => self.packs(4),
            5 => {
                r.zig();
                r.is(In::num, 0);
                self.bye = Some(r.text());
                r.text();
                r.end();
            }
            2 if body == [0; 4] => {}
            _ => return false,
        }
        self.flush();
        true
    }
    /// 3: we have all packs, 4: the order is fine.
    pub fn packs(&mut self, answer: u8) {
        let word = ["", "cancel", "downloading", "downloadingfinished", "resourcepackstackfinished"][answer as usize];
        self.send(8, Out::default().num(answer as u64 - 1).text(word));
    }
    pub fn handshake(&mut self, text: &str) {
        let p: Vec<&str> = text.split('.').collect();
        let head: serde_json::Value = serde_json::from_slice(&un64(p[0])).unwrap();
        let salt: serde_json::Value = serde_json::from_slice(&un64(p[1])).unwrap();
        let der = un64(head["x5u"].as_str().unwrap());
        let theirs = p384::PublicKey::from_sec1_bytes(&der[der.len() - 97..]).unwrap();
        use p384::ecdsa::signature::Verifier;
        let s = p384::ecdsa::Signature::from_slice(&un64(p[2])).unwrap();
        p384::ecdsa::VerifyingKey::from(theirs).verify(format!("{}.{}", p[0], p[1]).as_bytes(), &s).unwrap();
        let shared = p384::ecdh::diffie_hellman(self.account.key.as_nonzero_scalar(), theirs.as_affine());
        let key = Sha256::digest([&un64(salt["salt"].as_str().unwrap())[..], shared.raw_secret_bytes()].concat()).to_vec();
        let start = [&key[..12], &[0, 0, 0, 2]].concat();
        let aes = || Aes::new_from_slices(&key, &start).unwrap();
        self.crypt = Some(Crypt { down: aes(), up: aes(), key: key.clone(), counts: [0, 0] });
    }
}
