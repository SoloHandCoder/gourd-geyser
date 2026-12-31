//! The connection of clients from 26.60 on: an offer over HTTP, then WebRTC. The WebRTC part is str0m, which shares no
//! code for encryption and STUN with the plugin.
use crate::account::{Account, b64, es384, un64};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use p384::ecdsa::signature::Verifier;
use p384::ecdsa::{Signature, VerifyingKey};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::Instant;
use str0m::change::{SdpAnswer, SdpPendingOffer};
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc, RtcConfig};

pub struct Web {
    rtc: Rtc,
    here: SocketAddr,
    pending: Option<SdpPendingOffer>,
    /// The body of the request.
    pub offer: String,
    reliable: ChannelId,
    open: bool,
    waiting: VecDeque<Vec<u8>>,
    piece: Vec<u8>,
    left: Option<u8>,
    pub out: Vec<(SocketAddr, Vec<u8>)>,
    pub messages: VecDeque<Vec<u8>>,
    pub closed: bool,
    /// Someone else sends packets in our name, so the server's answers can be nonsense.
    pub lenient: bool,
}
fn prints(sdp: &str) -> Vec<u8> {
    let all: Vec<Value> = sdp
        .lines()
        .filter_map(|l| l.strip_prefix("a=fingerprint:"))
        .map(|f| f.trim().split_once(' ').unwrap())
        .map(|(a, d)| json!({ "algorithm": a, "digest": d }))
        .collect();
    json!({ "fingerprint": all }).to_string().into_bytes()
}
/// The body of a request, signed by the account.
pub fn sign(sdp: &str, account: &Account) -> String {
    let signed = es384(&account.key, json!({ "alg": "ES384" }), &prints(sdp));
    let (head, rest) = signed.split_once('.').unwrap();
    let assertion = json!({ "token": account.token, "fingerprints": format!("{head}..{}", rest.split_once('.').unwrap().1) });
    let envelope =
        json!({ "idp": { "domain": "authorization.franchise.minecraft-services.net", "protocol": "default" }, "assertion": assertion.to_string() });
    let at = sdp.find("m=").unwrap();
    format!("{}a=identity:{}\r\n{}", &sdp[..at], BASE64_STANDARD.encode(envelope.to_string()), &sdp[at..])
}
/// Checks who the server says it is, and gives its key.
pub fn server_key(sdp: &str) -> Vec<u8> {
    let line = sdp.lines().find_map(|l| l.strip_prefix("a=identity:")).expect("the server doesn't say who it is");
    let envelope: Value = serde_json::from_slice(&BASE64_STANDARD.decode(line.trim()).unwrap()).unwrap();
    let assertion: Value = serde_json::from_str(envelope["assertion"].as_str().unwrap()).unwrap();
    let token = assertion["token"].as_str().unwrap();
    let parts: Vec<&str> = token.split('.').collect();
    let claims: Value = serde_json::from_slice(&un64(parts[1])).unwrap();
    let point = [&[4][..], &un64(claims["cpk"]["x"].as_str().unwrap()), &un64(claims["cpk"]["y"].as_str().unwrap())].concat();
    let key = VerifyingKey::from_sec1_bytes(&point).unwrap();
    let check = |text: String, s: &str| key.verify(text.as_bytes(), &Signature::from_slice(&un64(s)).unwrap()).unwrap();
    check(format!("{}.{}", parts[0], parts[1]), parts[2]);
    let (head, s) = assertion["fingerprints"].as_str().unwrap().split_once("..").unwrap();
    check(format!("{head}.{}", b64(&prints(sdp))), s);
    point
}

impl Web {
    pub fn new(here: SocketAddr, account: &Account) -> Self {
        let mut rtc = RtcConfig::new().set_crypto_provider(str0m::crypto::from_feature_flags().into()).build(Instant::now());
        rtc.add_local_candidate(Candidate::host(here, "udp").unwrap());
        let mut sdp = rtc.sdp_api();
        let reliable = sdp.add_channel("ReliableDataChannel".into());
        let reliability = Reliability::MaxRetransmits { retransmits: 0 };
        sdp.add_channel_with_config(ChannelConfig { label: "UnreliableDataChannel".into(), ordered: false, reliability, ..Default::default() });
        let (offer, pending) = sdp.apply().unwrap();
        Self {
            rtc,
            here,
            pending: Some(pending),
            offer: sign(&offer.to_sdp_string(), account),
            reliable,
            open: false,
            waiting: VecDeque::new(),
            piece: vec![],
            left: None,
            out: vec![],
            messages: VecDeque::new(),
            closed: false,
            lenient: false,
        }
    }
    /// The server's answer to the request.
    pub fn answer(&mut self, sdp: &str) {
        server_key(sdp);
        let plain: String = sdp.lines().filter(|l| !l.starts_with("a=identity")).flat_map(|l| [l, "\r\n"]).collect();
        let answer = SdpAnswer::from_sdp_string(&plain).unwrap();
        self.rtc.sdp_api().accept_answer(self.pending.take().unwrap(), answer).unwrap();
    }
    pub fn is_open(&self) -> bool {
        self.open
    }
    pub fn send(&mut self, m: &[u8]) {
        let count = m.chunks(9999).count();
        self.waiting.extend(m.chunks(9999).enumerate().map(|(i, c)| [&[(count - 1 - i) as u8], c].concat()));
    }
    pub fn receive(&mut self, from: SocketAddr, data: &[u8]) {
        assert!(!data.is_empty());
        let r = match Receive::new(Protocol::Udp, from, self.here, data) {
            Ok(r) => r,
            Err(_) if self.lenient => return,
            Err(_) => panic!("the server sent nonsense: {data:02x?}"),
        };
        if let Err(e) = self.rtc.handle_input(Input::Receive(Instant::now(), r)) {
            assert!(self.lenient, "{e:?}");
            self.closed = true;
            return;
        }
        self.poll();
    }
    pub fn tick(&mut self) {
        if self.closed {
            return;
        }
        self.rtc.handle_input(Input::Timeout(Instant::now())).unwrap();
        self.poll();
        while self.open
            && let Some(m) = self.waiting.front()
        {
            if !self.rtc.channel(self.reliable).is_some_and(|mut c| c.write(true, m).unwrap()) {
                break;
            }
            self.waiting.pop_front();
            self.poll();
        }
    }
    fn poll(&mut self) {
        if self.closed || !self.rtc.is_alive() {
            self.closed = true;
            return;
        }
        loop {
            match self.rtc.poll_output().unwrap() {
                Output::Timeout(_) => return,
                Output::Transmit(t) => self.out.push((t.destination, t.contents.to_vec())),
                Output::Event(Event::ChannelOpen(id, _)) => self.open |= id == self.reliable,
                Output::Event(Event::ChannelData(d)) => {
                    let (n, data) = d.data.split_first().unwrap();
                    assert!(d.binary && d.data.len() <= 10_000 && self.left.is_none_or(|l| l == *n), "pieces are in the wrong order");
                    self.piece.extend(data);
                    self.left = n.checked_sub(1);
                    if *n == 0 {
                        self.messages.push_back(std::mem::take(&mut self.piece));
                    }
                }
                Output::Event(Event::ChannelClose(_)) => self.closed = true,
                Output::Event(_) => {}
            }
        }
    }
    pub fn hang_up(&mut self) {
        let _ = self.rtc.close();
        self.poll();
        self.rtc.disconnect();
    }
}
