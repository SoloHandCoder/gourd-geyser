//! NetherNet: how Bedrock clients from 26.60 on connect, and the only way in for them. It is WebRTC, the technology of video
//! calls in browsers. The client sends an "offer" over HTTP, gets an "answer", and then both talk over UDP: STUN finds a
//! working address, DTLS encrypts, and SCTP makes sure that everything arrives.
//!
//! Written from Mojang's description, `NetherNetOnboardingGuide.md` in <https://github.com/Mojang/bedrock-protocol-docs>.
mod dtls;
mod http;
mod sdp;
mod stun;

use crate::auth::{self, Identity, Secret, ServiceKeys};
use crate::host::{Ms, random};
use dtls::{Certificate, Dtls};
use sctp_proto::{Association, AssociationHandle, DatagramEvent, Endpoint, Payload, PayloadProtocolIdentifier as Kind, StreamEvent};
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use stun::is_stun;
pub fn is_dtls(b: &[u8]) -> bool {
    b.len() > 13 && (20..64).contains(&b[0]) && b[1] == 0xfe
}

/// The biggest piece of a message that all known clients take, one byte of header included.
const PIECE: usize = 10_000;
const MAX_MESSAGE: usize = 12 << 20;
const MAX_QUEUE: usize = 32 << 20;
const MAX_CONNECTIONS_PER_ADDRESS: usize = 10;
const MAX_CONNECTIONS: usize = 500;
const MAX_TCP_PER_ADDRESS: usize = 16;
const MAX_TCP: usize = 1000;
const TCP_IDLE: Ms = 30_000;
/// Offers per minute from one address. Checking one costs a few milliseconds.
const MAX_OFFERS: u32 = 30;
/// A client asks every few seconds whether the address still works.
const TIMEOUT: Ms = 20_000;

#[derive(Debug, PartialEq)]
pub enum Event {
    /// Someone has a connection, and has proven to have the key in the identity.
    Opened(u32, SocketAddr, Identity),
    Message(u32, Vec<u8>),
    Closed(u32, String),
}
/// What to do on the TCP side.
#[derive(Debug, PartialEq)]
pub enum Tcp {
    Send(Vec<u8>),
    Close,
}
/// How to judge offers, and what to say about the server.
pub struct Rules<'a> {
    pub keys: Option<&'a ServiceKeys>,
    pub verify: bool,
    /// Seconds since 1970.
    pub time: u64,
    pub status: &'a str,
    /// The UDP port that clients shall use.
    pub port: u16,
    /// Addresses the owner wrote into the settings.
    pub addresses: &'a [String],
    /// The name that clients may show when they ask whether to trust this server.
    pub name: &'a str,
}
struct Conn {
    http: http::Http,
    from: SocketAddr,
    /// The address of this computer that the client reached.
    local: Option<IpAddr>,
    last: Ms,
}
struct Peer {
    identity: Identity,
    password: String,
    address: Option<SocketAddr>,
    from: IpAddr,
    last: Ms,
    started: Ms,
    dtls: Dtls,
    sctp: Sctp,
    open: bool,
    why: Option<String>,
}
pub struct NetherNet {
    secret: Secret,
    certificate: Rc<Certificate>,
    tcp: HashMap<u32, Conn>,
    peers: HashMap<u32, Peer>,
    names: HashMap<String, u32>,
    addresses: HashMap<SocketAddr, u32>,
    offers: HashMap<IpAddr, u32>,
    minute: Ms,
    next: u32,
    events: VecDeque<Event>,
    out: Vec<(SocketAddr, Vec<u8>)>,
    /// Lines for the debug log.
    pub notes: Vec<String>,
}

fn random_text<const N: usize>() -> String {
    auth::base64_url(&random::<N>()).replace(['-', '_'], "x")
}

impl NetherNet {
    /// `secret` is the key by which clients recognise this server. It must stay the same for years.
    pub fn new(secret: Secret) -> Self {
        sctp_proto::set_fill(|b| b.chunks_mut(32).for_each(|c| c.copy_from_slice(&random::<32>()[..c.len()])));
        Self {
            secret,
            certificate: Rc::new(Certificate::new()),
            tcp: HashMap::new(),
            peers: HashMap::new(),
            names: HashMap::new(),
            addresses: HashMap::new(),
            offers: HashMap::new(),
            minute: 0,
            next: 1,
            events: VecDeque::new(),
            out: vec![],
            notes: vec![],
        }
    }
    pub fn count(&self) -> usize {
        self.peers.len()
    }
    pub fn event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }
    pub fn take_packets(&mut self) -> Vec<(SocketAddr, Vec<u8>)> {
        std::mem::take(&mut self.out)
    }

    // ---- HTTP ----

    /// Someone connected over TCP. `false`: hang up.
    pub fn tcp_open(&mut self, now: Ms, id: u32, from: SocketAddr, local: Option<IpAddr>) -> bool {
        if self.tcp.len() >= MAX_TCP || self.tcp.values().filter(|c| c.from.ip() == from.ip()).count() >= MAX_TCP_PER_ADDRESS {
            return false;
        }
        self.tcp.insert(id, Conn { http: http::Http::default(), from, local, last: now });
        true
    }
    pub fn tcp_closed(&mut self, id: u32) {
        self.tcp.remove(&id);
    }
    pub fn tcp_data(&mut self, now: Ms, id: u32, data: &[u8], rules: &Rules) -> Vec<Tcp> {
        let mut out = vec![];
        let Some(mut c) = self.tcp.remove(&id) else { return vec![Tcp::Close] };
        c.last = now;
        c.http.add(data);
        loop {
            match c.http.next() {
                http::Next::Wait(ask) => {
                    if ask {
                        out.push(Tcp::Send(b"HTTP/1.1 100 Continue\r\n\r\n".to_vec()));
                    }
                    self.tcp.insert(id, c);
                    return out;
                }
                http::Next::Bad(why) => {
                    self.notes.push(format!("{}: hung up the TCP connection: {why}", c.from));
                    out.push(Tcp::Close);
                    return out;
                }
                http::Next::Request(r) => {
                    out.push(Tcp::Send(self.request(now, &c, &r, rules)));
                    if !r.keep {
                        out.push(Tcp::Close);
                        return out;
                    }
                }
            }
        }
    }
    fn request(&mut self, now: Ms, c: &Conn, r: &http::Request, rules: &Rules) -> Vec<u8> {
        let path = r.path.split('?').next().unwrap_or_default().trim_end_matches('/');
        let id = path.strip_prefix("/v1/join/");
        match (r.method.as_str(), id) {
            ("GET" | "HEAD", None) if path == "/v1/join" => http::answer(200, "application/json", rules.status, r.keep),
            ("POST", Some(_)) => match self.offer(now, c, r, rules) {
                Ok(answer) => http::answer(200, "application/sdp", &answer, r.keep),
                Err((status, why)) => {
                    self.notes.push(format!("{}: refused its offer with {status}: {why}", c.from));
                    http::answer(status, "text/plain", &why, r.keep)
                }
            },
            (_, Some(_)) => http::answer(405, "text/plain", "", r.keep),
            _ => http::answer(404, "text/plain", "", r.keep),
        }
    }
    fn offer(&mut self, now: Ms, c: &Conn, r: &http::Request, rules: &Rules) -> Result<String, (u16, String)> {
        let n = self.offers.entry(c.from.ip()).or_default();
        *n += 1;
        if *n > MAX_OFFERS {
            return Err((429, "too many tries, wait a minute".into()));
        }
        if self.peers.len() >= MAX_CONNECTIONS || self.peers.values().filter(|p| p.from == c.from.ip()).count() >= MAX_CONNECTIONS_PER_ADDRESS {
            return Err((503, "there are too many connections already".into()));
        }
        let offer = sdp::Offer::read(&r.body).map_err(|e| (400, e))?;
        let identity = auth::check_offer(&r.body, rules.keys, rules.verify, rules.time).map_err(|e| (401, e))?;

        // Where the client finds us. The address it typed is known to work, unless only TCP is forwarded.
        let mut addresses: Vec<(String, u16)> = vec![];
        let mut add = |name: String, port: u16| {
            let ip = name.parse::<IpAddr>().ok();
            if !addresses.iter().any(|a| a.0 == name && a.1 == port) && !ip.is_some_and(|ip| ip.is_unspecified()) {
                addresses.push((name, port));
            }
        };
        for a in rules.addresses {
            if let Some((name, port)) = http::host_and_port(a) {
                add(name, port.unwrap_or(rules.port));
            }
        }
        let host = http::host_and_port(&r.host);
        if let Some((name, port)) = &host
            && name.parse::<IpAddr>().is_ok()
        {
            add(name.clone(), port.unwrap_or(rules.port));
        }
        if let Some(ip) = c.local {
            add(ip.to_canonical().to_string(), rules.port);
        }
        // A game on this computer sends from its address in the network, and Windows lets no such packet through to 127.0.0.1.
        // But that address is ours, too.
        if c.from.ip().to_canonical().is_loopback() {
            offer.addresses.iter().filter(|ip| !ip.is_loopback()).for_each(|ip| add(ip.to_string(), rules.port));
        }
        if let Some((name, port)) = host
            && name.parse::<IpAddr>().is_err()
        {
            add(name, port.unwrap_or(rules.port));
        }

        let (user, password) = (random_text::<6>(), random_text::<24>());
        let answer = sdp::Answer { user: &user, password: &password, fingerprint: self.certificate.fingerprint(), addresses: &addresses };
        let text = answer.write(&offer, |s| auth::server_identity(s, &self.secret, rules.name, rules.time));
        let list = addresses.iter().map(|(a, p)| format!("{a} port {p}")).collect::<Vec<_>>().join(", ");
        self.notes.push(format!("{}: offer of {:?} accepted, client name {}; told it to use UDP at {list}", c.from, identity.name, offer.user));
        let id = self.next;
        self.next += 1;
        self.names.insert(user, id);
        let peer = Peer {
            identity,
            password,
            address: None,
            from: c.from.ip(),
            last: now,
            started: now,
            dtls: Dtls::new(now, self.certificate.clone(), offer.fingerprint),
            sctp: Sctp::new(offer.max_message),
            open: false,
            why: None,
        };
        self.peers.insert(id, peer);
        Ok(text)
    }

    // ---- UDP ----

    /// A UDP packet for which [`is_stun`] or [`is_dtls`] is true.
    pub fn receive(&mut self, now: Ms, from: SocketAddr, data: &[u8]) -> Result<(), &'static str> {
        if is_stun(data) {
            let r = stun::Request::read(data)?;
            let (id, p) = self.names.get(r.to).and_then(|id| Some((*id, self.peers.get_mut(id)?))).ok_or("a STUN request for nobody")?;
            if !r.check(&p.password) {
                return Err("a STUN request with a wrong password");
            }
            p.last = now;
            self.out.push((from, r.answer(&p.password, from)));
            if p.address.is_none() || r.chosen && p.address != Some(from) {
                if let Some(old) = p.address.replace(from) {
                    self.addresses.remove(&old);
                }
                if self.addresses.insert(from, id).is_none_or(|o| o != id) {
                    self.notes.push(format!("{from}: the UDP connection of {:?} works", p.identity.name));
                }
            }
            return Ok(());
        }
        let p = self.addresses.get(&from).and_then(|id| self.peers.get_mut(id)).ok_or("encrypted data from an unknown address")?;
        let before = p.dtls.stage();
        let r = p.dtls.receive(now, data);
        if before != p.dtls.stage() {
            self.notes.push(format!("{from}: encryption (DTLS) step {before} is done"));
        }
        for d in r? {
            p.sctp.receive(now, d);
        }
        Ok(())
    }
    /// Sends a message on the channel on which nothing gets lost.
    pub fn send(&mut self, id: u32, data: &[u8]) {
        if let Some(p) = self.peers.get_mut(&id) {
            p.sctp.send(data);
        }
    }
    /// Hangs up as soon as everything was sent.
    pub fn close(&mut self, id: u32, why: &str) {
        if let Some(p) = self.peers.get_mut(&id)
            && p.why.is_none()
        {
            p.why = Some(why.into());
            p.started = p.last;
            self.events.push_back(Event::Closed(id, why.into()));
        }
    }
    /// Has to be called often, best every 10 to 50 ms and after packets came.
    pub fn work(&mut self, now: Ms) {
        if now >= self.minute + 60_000 {
            self.minute = now;
            self.offers.clear();
        }
        let mut gone = vec![];
        for (id, p) in &mut self.peers {
            p.dtls.work(now);
            if p.dtls.is_open() {
                p.sctp.work(now);
                for d in p.sctp.out.drain(..) {
                    p.dtls.send(&d);
                }
            }
            for m in p.sctp.messages.drain(..) {
                if p.why.is_none() {
                    if !p.open {
                        p.open = true;
                        let address = p.address.unwrap_or(SocketAddr::new(p.from, 0));
                        self.events.push_back(Event::Opened(*id, address, p.identity.clone()));
                    }
                    self.events.push_back(Event::Message(*id, m));
                }
            }
            if p.why.is_some() && (p.sctp.is_empty() || now > p.started + 5000) {
                p.dtls.close();
                gone.push((*id, None));
            } else if p.dtls.is_closed() {
                gone.push((*id, Some("the client closed the connection".to_owned())));
            } else if let Some(why) = p.sctp.lost.take() {
                gone.push((*id, Some(why)));
            } else if now > p.last + TIMEOUT {
                let why = match p.address {
                    None => "no UDP packet of the client arrived. Is the UDP port open, and is public_address right?",
                    Some(_) => "nothing came from it for 20 seconds",
                };
                gone.push((*id, Some(why.to_owned())));
            }
            if let Some(a) = p.address {
                self.out.extend(p.dtls.take_packets().into_iter().map(|d| (a, d)));
            }
        }
        for (id, why) in gone {
            let Some(p) = self.peers.remove(&id) else { continue };
            self.names.retain(|_, i| *i != id);
            self.addresses.retain(|_, i| *i != id);
            if let Some(why) = why
                && p.why.is_none()
            {
                if p.open {
                    self.events.push_back(Event::Closed(id, why));
                } else {
                    let step = p.dtls.stage();
                    self.notes.push(format!("the connection of {:?} from {} never opened: {why} (encryption step {step})", p.identity.name, p.from));
                }
            }
        }
    }
    /// TCP connections on which nothing happens; hang them up.
    pub fn idle_tcp(&mut self, now: Ms) -> Vec<u32> {
        let old: Vec<u32> = self.tcp.iter().filter(|(_, c)| now > c.last + TCP_IDLE).map(|c| *c.0).collect();
        old.iter().for_each(|id| drop(self.tcp.remove(id)));
        old
    }
}

/// The SCTP library wants moments of the system's clock, which a plugin can't ask for. It only compares and adds them, so
/// that any will do.
fn moment(ms: Ms) -> Instant {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *START.get_or_init(Instant::now) + Duration::from_millis(ms)
    }
    #[cfg(target_arch = "wasm32")]
    {
        const { assert!(size_of::<Instant>() == size_of::<Duration>()) };
        // SAFETY: without a clock, the standard library's `Instant` is nothing but a `Duration`. The sizes are compared
        // above, and `a_moment_is_right` below checks the rest when the plugin starts.
        unsafe { std::mem::transmute::<Duration, Instant>(Duration::from_millis(ms)) }
    }
}
/// Whether [`moment`] works with the standard library this was built with.
pub fn a_moment_is_right() -> bool {
    moment(5000).checked_duration_since(moment(1500)) == Some(Duration::from_millis(3500)) && moment(1) + Duration::from_millis(9) == moment(10)
}

/// SCTP and the two channels on it.
struct Sctp {
    endpoint: Endpoint,
    connection: Option<(AssociationHandle, Association)>,
    reliable: Option<u16>,
    unreliable: Option<u16>,
    /// The beginning of a message that came in pieces.
    begun: Vec<u8>,
    pieces: u8,
    piece: usize,
    waiting: VecDeque<Vec<u8>>,
    waiting_bytes: usize,
    messages: Vec<Vec<u8>>,
    out: Vec<Vec<u8>>,
    lost: Option<String>,
}
impl Sctp {
    fn new(max_message: usize) -> Self {
        let mut server = sctp_proto::ServerConfig::new();
        let t = sctp_proto::TransportConfig::default().with_max_receive_message_size(262_144).with_max_send_message_size(262_144);
        // the defaults are for slow networks of long ago
        let t = t.with_rto_initial_ms(500).with_rto_min_ms(200).with_rto_max_ms(5000).with_max_num_inbound_streams(1024);
        server.transport = Arc::new(t);
        Self {
            endpoint: Endpoint::new(Arc::new(sctp_proto::EndpointConfig::new()), Some(Arc::new(server))),
            connection: None,
            reliable: None,
            unreliable: None,
            begun: vec![],
            pieces: 0,
            piece: max_message.clamp(1000, PIECE) - 1,
            waiting: VecDeque::new(),
            waiting_bytes: 0,
            messages: vec![],
            out: vec![],
            lost: None,
        }
    }
    /// Whether everything we said arrived.
    fn is_empty(&mut self) -> bool {
        let (Some((_, a)), Some(id)) = (&mut self.connection, self.reliable) else { return true };
        self.waiting.is_empty() && a.stream(id).and_then(|s| s.buffered_amount()).unwrap_or(0) == 0
    }
    fn receive(&mut self, now: Ms, data: Vec<u8>) {
        // there is only one other side, whatever its address is
        let from = SocketAddr::from(([127, 0, 0, 1], 5000));
        let Some((handle, event)) = self.endpoint.handle(moment(now), from, None, None, data.into()) else { return };
        match event {
            DatagramEvent::NewAssociation(a) => {
                if self.connection.is_none() {
                    self.connection = Some((handle, a));
                }
            }
            DatagramEvent::AssociationEvent(e) => {
                if let Some((h, a)) = &mut self.connection
                    && *h == handle
                {
                    a.handle_event(e);
                }
            }
        }
        self.read();
    }
    fn send(&mut self, data: &[u8]) {
        let count = data.len().div_ceil(self.piece);
        if count > 256 || self.waiting_bytes + data.len() > MAX_QUEUE {
            self.lost = Some("the client doesn't take what the server sends".into());
            return;
        }
        for (i, part) in data.chunks(self.piece).enumerate() {
            let mut m = Vec::with_capacity(part.len() + 1);
            m.push((count - 1 - i) as u8);
            m.extend_from_slice(part);
            self.waiting_bytes += m.len();
            self.waiting.push_back(m);
        }
    }
    fn work(&mut self, now: Ms) {
        let now = moment(now);
        if let Some((_, a)) = &mut self.connection {
            while a.poll_timeout().is_some_and(|t| t <= now) {
                a.handle_timeout(now);
            }
        }
        self.read();
        if let Some((_, a)) = &mut self.connection
            && let Some(id) = self.reliable
            && let Ok(mut s) = a.stream(id)
        {
            while s.buffered_amount().is_ok_and(|n| n < 256 << 10)
                && let Some(m) = self.waiting.pop_front()
            {
                self.waiting_bytes -= m.len();
                if let Err(e) = s.write_with_ppi(&m, Kind::Binary) {
                    self.lost = Some(format!("can't send: {e}"));
                }
            }
        }
        let mut put = |t: sctp_proto::Transmit| {
            if let Payload::RawEncode(parts) = t.payload {
                self.out.extend(parts.into_iter().map(|b| b.to_vec()));
            }
        };
        while let Some(t) = self.endpoint.poll_transmit() {
            put(t);
        }
        if let Some((h, a)) = &mut self.connection {
            while let Some(t) = a.poll_transmit(now) {
                put(t);
            }
            while let Some(e) = a.poll_endpoint_event() {
                if let Some(e) = self.endpoint.handle_event(*h, e) {
                    a.handle_event(e);
                }
            }
        }
    }
    fn read(&mut self) {
        let Some((_, a)) = &mut self.connection else { return };
        let mut streams = vec![];
        while let Some(e) = a.poll() {
            match e {
                sctp_proto::Event::Stream(StreamEvent::Readable { id }) => streams.push(id),
                sctp_proto::Event::Stream(StreamEvent::Finished { id }) if Some(id) == self.reliable => {
                    self.lost = Some("the client closed the channel".into());
                }
                sctp_proto::Event::HandshakeFailed { reason } | sctp_proto::Event::AssociationLost { reason } => {
                    self.lost = Some(format!("SCTP: {reason}"));
                }
                _ => {}
            }
        }
        while a.accept_stream().is_some() {}
        for id in streams {
            let Ok(mut s) = a.stream(id) else { continue };
            while let Ok(Some(chunks)) = s.read_sctp() {
                let mut b = vec![0; chunks.len()];
                if chunks.read(&mut b).is_err() {
                    continue;
                }
                match chunks.ppi {
                    Kind::Dcep => {
                        // "open", with a name at the end
                        if b.first() == Some(&3) && b.len() >= 12 {
                            let size = u16::from_be_bytes([b[8], b[9]]) as usize;
                            match b.get(12..12 + size) {
                                Some(b"ReliableDataChannel") => self.reliable = Some(id),
                                Some(b"UnreliableDataChannel") => self.unreliable = Some(id),
                                _ => continue,
                            }
                            let _ = s.write_with_ppi(&[2], Kind::Dcep);
                        }
                    }
                    Kind::Binary | Kind::String if b.len() > 1 => {
                        if Some(id) == self.unreliable {
                            if b[0] == 0 {
                                self.messages.push(b.split_off(1));
                            }
                        } else if Some(id) == self.reliable {
                            if !self.begun.is_empty() && b[0].wrapping_add(1) != self.pieces || self.begun.len() + b.len() > MAX_MESSAGE {
                                self.lost = Some("a message in pieces has the wrong pieces".into());
                                return;
                            }
                            self.pieces = b[0];
                            self.begun.extend_from_slice(&b[1..]);
                            if self.pieces == 0 {
                                self.messages.push(std::mem::take(&mut self.begun));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}
