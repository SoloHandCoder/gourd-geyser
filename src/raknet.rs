//! RakNet: the protocol on top of UDP that Bedrock clients up to 26.52 use. It finds servers for the server list, and makes a
//! connection in which nothing gets lost and everything arrives in order.
//!
//! Written from the description at <https://wiki.vg/Raknet_Protocol> and the behaviour of other servers. Nothing here opens a
//! socket or looks at a clock: packets and the time come in, packets go out.
use crate::host::{Ms, random};
use crate::io::{Bad, Reader, Writer};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};

pub const MAGIC: [u8; 16] = [0, 255, 255, 0, 254, 254, 254, 254, 253, 253, 253, 253, 0x12, 0x34, 0x56, 0x78];
/// The version of RakNet itself in all supported Bedrock versions.
pub const VERSION: u8 = 11;
const MIN_MTU: usize = 576;
const MAX_MTU: usize = 1400;
/// IP and UDP headers count for the MTU, too.
const UDP_HEADER: usize = 28;
/// A frame of ours: header, sizes, number, order and split info.
const FRAME_HEADER: usize = 3 + 3 + 4 + 10;

const TIMEOUT: Ms = 15_000;
const MAX_CONNECTIONS_PER_ADDRESS: usize = 10;
const MAX_CONNECTIONS: usize = 500;
/// Datagrams per second from one address; more are ignored. A walking player sends about 25.
const MAX_DATAGRAMS: u32 = 1500;
/// Answers to the server list per second, for all together.
const MAX_PONGS: u32 = 1000;
const MAX_SPLIT_PARTS: u32 = 2048;
const MAX_SPLITS: usize = 16;
/// Bytes of unfinished messages that one connection may keep here. A login with a big skin has about 1 MB, never more than 10.
const MAX_HELD: usize = 12 << 20;
/// How far ahead datagram and message numbers may be.
const WINDOW: u32 = 4096;
const MAX_QUEUE: usize = 32 << 20;

/// What happened on a connection.
#[derive(Debug, PartialEq)]
pub enum Event {
    Opened(SocketAddr),
    /// A message for the game: everything after the 0xfe.
    Message(SocketAddr, Vec<u8>),
    Closed(SocketAddr, &'static str),
}

#[derive(Default)]
pub struct RakNet {
    guid: u64,
    secret: [u8; 32],
    connections: HashMap<SocketAddr, Connection>,
    traffic: HashMap<IpAddr, u32>,
    pongs: u32,
    second: Ms,
    /// The text for the server list.
    pub status: String,
    out: Vec<(SocketAddr, Vec<u8>)>,
    events: VecDeque<Event>,
}

struct Connection {
    mtu: usize,
    /// A random number of the client, new for each start of the game.
    guid: u64,
    /// It sent the "new incoming connection" packet, and so really got our answer.
    open: bool,
    last: Ms,
    /// Datagrams that came: the next expected one, and those after it that were already here.
    next_datagram: u32,
    acks: Vec<u32>,
    naks: Vec<u32>,
    seen: Window,
    ordered_in: HashMap<u8, Ordered>,
    sequenced_in: HashMap<u8, u32>,
    splits: HashMap<u16, Split>,
    held: usize,
    out_datagram: u32,
    out_reliable: u32,
    out_ordered: u32,
    out_split: u16,
    queue: VecDeque<Frame>,
    queued: usize,
    flying: BTreeMap<u32, Flying>,
    flying_bytes: usize,
    window: f64,
    slow_start: f64,
    rtt: f64,
    rtt_var: f64,
    next_ping: Ms,
    closing: Option<Ms>,
}
#[derive(Default)]
struct Ordered {
    next: u32,
    waiting: BTreeMap<u32, Vec<u8>>,
}
struct Split {
    parts: Vec<Option<Vec<u8>>>,
    missing: usize,
    how: Frame,
}
struct Flying {
    sent: Ms,
    tries: u32,
    bytes: usize,
    frames: Vec<Frame>,
}
#[derive(Clone, Default, Debug)]
struct Frame {
    reliability: u8,
    number: u32,
    sequence: u32,
    order: u32,
    channel: u8,
    split: Option<(u32, u16, u32)>,
    data: Vec<u8>,
}
/// Remembers which numbers came already.
#[derive(Default)]
struct Window {
    next: u32,
    after: std::collections::BTreeSet<u32>,
}
impl Window {
    /// Whether the number is new. Numbers that are far off are not.
    fn add(&mut self, n: u32) -> bool {
        let ahead = n.wrapping_sub(self.next) & 0xff_ffff;
        if ahead >= WINDOW || !self.after.insert(n) {
            return false;
        }
        while self.after.remove(&self.next) {
            self.next = (self.next + 1) & 0xff_ffff;
        }
        true
    }
}

fn reliable(r: u8) -> bool {
    matches!(r, 2 | 3 | 4 | 6 | 7)
}
fn sequenced(r: u8) -> bool {
    matches!(r, 1 | 4)
}
fn ordered(r: u8) -> bool {
    matches!(r, 1 | 3 | 4 | 7)
}
fn u24(r: &mut Reader) -> Result<u32, Bad> {
    let b = r.take(3)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], 0]))
}
impl Writer {
    fn u24(&mut self, v: u32) -> &mut Self {
        self.bytes(&v.to_le_bytes()[..3])
    }
    fn address(&mut self, a: SocketAddr) -> &mut Self {
        match a.ip().to_canonical() {
            IpAddr::V4(ip) => self.u8(4).bytes(&ip.octets().map(|b| !b)).u16_be(a.port()),
            IpAddr::V6(ip) => self.u8(6).u16(10).u16_be(a.port()).u32(0).bytes(&ip.octets()).u32(0),
        }
    }
}
fn read_address(r: &mut Reader) -> Result<(), Bad> {
    match r.u8()? {
        4 => r.take(6),
        6 => r.take(28),
        _ => return Err("an address in it is neither IPv4 nor IPv6"),
    }?;
    Ok(())
}

impl Frame {
    fn read(r: &mut Reader) -> Result<Self, Bad> {
        let flags = r.u8()?;
        let bits = r.u16_be()? as usize;
        let size = bits.div_ceil(8);
        let mut f = Frame { reliability: flags >> 5, ..Frame::default() };
        if reliable(f.reliability) {
            f.number = u24(r)?;
        }
        if sequenced(f.reliability) {
            f.sequence = u24(r)?;
        }
        if ordered(f.reliability) {
            (f.order, f.channel) = (u24(r)?, r.u8()?);
        }
        if flags & 16 != 0 {
            f.split = Some((r.u32_be()?, r.u16_be()?, r.u32_be()?));
        }
        if size == 0 || f.channel > 31 {
            return Err("a RakNet frame makes no sense");
        }
        f.data = r.take(size)?.to_vec();
        Ok(f)
    }
    fn write(&self, w: &mut Writer) {
        w.u8(self.reliability << 5 | (self.split.is_some() as u8) << 4).u16_be((self.data.len() * 8) as u16);
        if reliable(self.reliability) {
            w.u24(self.number);
        }
        if ordered(self.reliability) {
            w.u24(self.order).u8(self.channel);
        }
        if let Some((count, id, i)) = self.split {
            w.u32_be(count).u16_be(id).u32_be(i);
        }
        w.bytes(&self.data);
    }
    fn size(&self) -> usize {
        FRAME_HEADER + self.data.len()
    }
}

impl RakNet {
    pub fn new() -> Self {
        Self { guid: u64::from_le_bytes(random()) >> 1, secret: random(), ..Self::default() }
    }
    /// The number that tells servers apart. It is part of the server list text as well.
    pub fn guid(&self) -> u64 {
        self.guid
    }
    pub fn count(&self) -> usize {
        self.connections.len()
    }
    /// Something the client can send back but nobody can guess, so that a faked sender address doesn't get a connection.
    fn cookie(&self, a: SocketAddr) -> u32 {
        use sha2::Digest;
        let h = sha2::Sha256::new().chain_update(self.secret).chain_update(a.to_string());
        u32::from_le_bytes(h.finalize()[..4].try_into().unwrap_or_default())
    }

    /// A UDP packet came. Says what is wrong with it, for the debug log.
    pub fn receive(&mut self, now: Ms, from: SocketAddr, data: &[u8]) -> Result<(), Bad> {
        let n = self.traffic.entry(from.ip()).or_default();
        *n += 1;
        if *n > MAX_DATAGRAMS {
            return Ok(()); // a flood; no word about it in the log for each packet
        }
        let Some(&id) = data.first() else { return Ok(()) };
        if id & 0x80 != 0 {
            let Some(c) = self.connections.get_mut(&from) else { return Ok(()) };
            c.last = now;
            let r = match id {
                0xc0.. => c.acknowledged(now, &data[1..]),
                0xa0..0xc0 => c.lost(now, &data[1..]),
                _ => c.datagram(now, from, &data[1..], self.guid, &mut self.events),
            };
            if r == Err(TOO_MUCH) {
                self.close(from, "it sent too much");
            }
            return r;
        }
        let mut r = Reader(&data[1..]);
        match id {
            0x01 | 0x02 => {
                let time = r.i64_be()?;
                if r.take(16)? != MAGIC {
                    return Err("not a RakNet ping");
                }
                self.pongs += 1;
                if self.pongs <= MAX_PONGS {
                    let mut w = Writer::new();
                    w.u8(0x1c).i64_be(time).u64_be(self.guid).bytes(&MAGIC).u16_be(self.status.len() as u16).bytes(self.status.as_bytes());
                    self.out.push((from, w.0));
                }
            }
            0x05 => {
                if r.take(16)? != MAGIC {
                    return Err("not a RakNet connection request");
                }
                let mut w = Writer::new();
                if r.u8()? != VERSION {
                    w.u8(0x19).u8(VERSION).bytes(&MAGIC).u64_be(self.guid);
                    self.out.push((from, w.0));
                    return Err("it uses another version of RakNet");
                }
                let mtu = (data.len() + UDP_HEADER).min(MAX_MTU);
                w.u8(0x06).bytes(&MAGIC).u64_be(self.guid).bool(true).u32_be(self.cookie(from)).u16_be(mtu as u16);
                self.out.push((from, w.0));
            }
            0x07 => {
                if r.take(16)? != MAGIC {
                    return Err("not a RakNet connection request");
                }
                if r.u32_be()? != self.cookie(from) {
                    return Err("the cookie of the connection request is wrong");
                }
                r.bool()?;
                read_address(&mut r)?;
                let mtu = r.u16_be()? as usize;
                let guid = r.u64_be()?;
                let from_there = self.connections.keys().filter(|a| a.ip() == from.ip() && **a != from).count();
                if self.connections.get(&from).is_some_and(|c| c.guid == guid && (!c.open || now - c.last < 1000)) {
                    // the answer got lost; say it again below
                } else if self.connections.contains_key(&from) {
                    self.close(from, "it connected again");
                    self.connections.remove(&from);
                }
                if from_there >= MAX_CONNECTIONS_PER_ADDRESS || self.connections.len() >= MAX_CONNECTIONS {
                    let mut w = Writer::new();
                    w.u8(0x14).bytes(&MAGIC).u64_be(self.guid);
                    self.out.push((from, w.0));
                    return Err("there are too many connections already");
                }
                let mtu = mtu.clamp(MIN_MTU, MAX_MTU);
                self.connections.entry(from).or_insert_with(|| Connection::new(now, mtu, guid));
                let mut w = Writer::new();
                w.u8(0x08).bytes(&MAGIC).u64_be(self.guid).address(from).u16_be(mtu as u16).bool(false);
                self.out.push((from, w.0));
            }
            _ => return Err("not a RakNet packet"),
        }
        Ok(())
    }

    /// Sends the bytes of a message for the game. They arrive in the order in which they were sent.
    pub fn send(&mut self, to: SocketAddr, data: &[u8]) {
        let Some(c) = self.connections.get_mut(&to) else { return };
        let mut m = Vec::with_capacity(data.len() + 1);
        m.push(0xfe);
        m.extend_from_slice(data);
        c.send(3, m);
        if c.queued > MAX_QUEUE {
            self.close(to, "it doesn't take what the server sends");
        }
    }
    /// Says goodbye after everything that is waiting was sent.
    pub fn close(&mut self, who: SocketAddr, why: &'static str) {
        if let Some(c) = self.connections.get_mut(&who)
            && c.closing.is_none()
        {
            c.send(3, vec![0x15]);
            c.closing = Some(c.last + 5000);
            self.events.push_back(Event::Closed(who, why));
        }
    }
    /// Has to be called often, best every 10 to 50 ms and after packets came.
    pub fn work(&mut self, now: Ms) {
        if now >= self.second + 1000 {
            self.second = now;
            self.pongs = 0;
            self.traffic.clear();
        }
        let mut gone = vec![];
        for (a, c) in &mut self.connections {
            if now > c.last + TIMEOUT {
                gone.push((*a, true));
            } else if let Some(until) = c.closing
                && (c.queue.is_empty() && c.flying.is_empty() || now > until)
            {
                gone.push((*a, false));
            }
            c.work(now, *a, &mut self.out);
        }
        for (a, timeout) in gone {
            let c = self.connections.remove(&a);
            if timeout && c.is_some_and(|c| c.closing.is_none()) {
                self.events.push_back(Event::Closed(a, "nothing came from it for 15 seconds"));
            }
        }
    }
    pub fn event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }
    pub fn take_packets(&mut self) -> Vec<(SocketAddr, Vec<u8>)> {
        std::mem::take(&mut self.out)
    }
}

const TOO_MUCH: Bad = "it sent too much at once";
impl Connection {
    fn new(now: Ms, mtu: usize, guid: u64) -> Self {
        Self {
            mtu,
            guid,
            open: false,
            last: now,
            next_datagram: 0,
            acks: vec![],
            naks: vec![],
            seen: Window::default(),
            ordered_in: HashMap::new(),
            sequenced_in: HashMap::new(),
            splits: HashMap::new(),
            held: 0,
            out_datagram: 0,
            out_reliable: 0,
            out_ordered: 0,
            out_split: 0,
            queue: VecDeque::new(),
            queued: 0,
            flying: BTreeMap::new(),
            flying_bytes: 0,
            window: 32.0 * mtu as f64,
            slow_start: f64::MAX,
            rtt: 200.0,
            rtt_var: 100.0,
            next_ping: now + 5000,
            closing: None,
        }
    }
    fn datagram(&mut self, now: Ms, from: SocketAddr, data: &[u8], guid: u64, events: &mut VecDeque<Event>) -> Result<(), Bad> {
        let mut r = Reader(data);
        let n = u24(&mut r)?;
        let ahead = n.wrapping_sub(self.next_datagram) & 0xff_ffff;
        if ahead < WINDOW {
            // everything between was lost, or is only late
            self.naks.extend((0..ahead.min(512)).map(|i| (self.next_datagram + i) & 0xff_ffff));
            self.next_datagram = (n + 1) & 0xff_ffff;
        } else if ahead < 0x80_0000 {
            return Err("a RakNet number is far too high");
        }
        self.acks.push(n);
        while r.left() > 0 {
            let f = Frame::read(&mut r)?;
            if reliable(f.reliability) && !self.seen.add(f.number) {
                continue;
            }
            self.frame(now, from, f, guid, events)?;
        }
        Ok(())
    }
    fn frame(&mut self, now: Ms, from: SocketAddr, mut f: Frame, guid: u64, events: &mut VecDeque<Event>) -> Result<(), Bad> {
        if let Some((count, id, i)) = f.split.take() {
            if count > MAX_SPLIT_PARTS || i >= count {
                return Err("a split message has too many parts");
            }
            self.held += f.data.len();
            if self.held > MAX_HELD || self.splits.len() >= MAX_SPLITS && !self.splits.contains_key(&id) {
                return Err(TOO_MUCH);
            }
            let data = std::mem::take(&mut f.data);
            let s = self.splits.entry(id).or_insert_with(|| Split { parts: vec![None; count as usize], missing: count as usize, how: f });
            match s.parts.get_mut(i as usize) {
                Some(p @ None) => *p = Some(data),
                _ => {
                    self.held -= data.len();
                    return Err("a part of a split message came twice");
                }
            }
            s.missing -= 1;
            if s.missing > 0 {
                return Ok(());
            }
            let Some(s) = self.splits.remove(&id) else { return Ok(()) };
            f = s.how;
            f.data = s.parts.into_iter().flatten().flatten().collect();
            self.held -= f.data.len();
        }
        if sequenced(f.reliability) {
            let next = self.sequenced_in.entry(f.channel).or_default();
            if (f.sequence.wrapping_sub(*next) & 0xff_ffff) < 0x80_0000 {
                *next = (f.sequence + 1) & 0xff_ffff;
                return self.message(now, from, f.data, guid, events);
            }
            return Ok(());
        }
        if !ordered(f.reliability) {
            return self.message(now, from, f.data, guid, events);
        }
        let o = self.ordered_in.entry(f.channel).or_default();
        let ahead = f.order.wrapping_sub(o.next) & 0xff_ffff;
        if ahead >= WINDOW {
            return Ok(());
        }
        if ahead > 0 {
            self.held += f.data.len();
            if self.held > MAX_HELD {
                return Err(TOO_MUCH);
            }
            if let Some(twice) = o.waiting.insert(f.order, f.data) {
                self.held -= twice.len();
            }
            return Ok(());
        }
        let mut next = Some(f.data);
        while let Some(data) = next {
            let o = self.ordered_in.entry(f.channel).or_default();
            o.next = (o.next + 1) & 0xff_ffff;
            next = o.waiting.remove(&o.next);
            self.held -= next.as_ref().map_or(0, Vec::len);
            self.message(now, from, data, guid, events)?;
        }
        Ok(())
    }
    fn message(&mut self, now: Ms, from: SocketAddr, data: Vec<u8>, _guid: u64, events: &mut VecDeque<Event>) -> Result<(), Bad> {
        let mut r = Reader(&data);
        let mut w = Writer::new();
        match r.u8()? {
            0xfe if self.open => {
                if self.closing.is_none() {
                    events.push_back(Event::Message(from, data[1..].to_vec()));
                }
            }
            0x00 => {
                w.u8(0x03).i64_be(r.i64_be()?).i64_be(now as i64);
                self.send(0, w.0);
            }
            0x03 => {}
            0x09 => {
                r.u64_be()?;
                let time = r.i64_be()?;
                w.u8(0x10).address(from).u16_be(0);
                for _ in 0..20 {
                    w.address(SocketAddr::from(([255, 255, 255, 255], 19132)));
                }
                w.i64_be(time).i64_be(now as i64);
                self.send(3, w.0);
            }
            0x13 => {
                if !self.open {
                    self.open = true;
                    events.push_back(Event::Opened(from));
                }
            }
            0x15 => {
                if self.closing.is_none() {
                    events.push_back(Event::Closed(from, "the client closed the connection"));
                }
                self.closing = Some(now);
                self.queue.clear();
                self.flying.clear();
            }
            _ => return Err("an unknown message inside of a RakNet connection"),
        }
        Ok(())
    }
    fn send(&mut self, reliability: u8, data: Vec<u8>) {
        if self.closing.is_some() {
            return;
        }
        let order = self.out_ordered;
        if ordered(reliability) {
            self.out_ordered = (self.out_ordered + 1) & 0xff_ffff;
        }
        let room = self.mtu - UDP_HEADER - 4 - FRAME_HEADER;
        let count = data.len().div_ceil(room) as u32;
        let id = self.out_split;
        if count > 1 {
            self.out_split = self.out_split.wrapping_add(1);
        }
        for (i, part) in data.chunks(room).enumerate() {
            let mut f = Frame { reliability, order, data: part.to_vec(), ..Frame::default() };
            if count > 1 {
                f.split = Some((count, id, i as u32));
                f.reliability = if reliability == 0 { 2 } else { reliability };
            }
            if reliable(f.reliability) {
                f.number = self.out_reliable;
                self.out_reliable = (self.out_reliable + 1) & 0xff_ffff;
            }
            self.queued += f.size();
            self.queue.push_back(f);
        }
    }
    /// Lists of numbers in acknowledgements. They may cover a lot, but only what is really on its way counts.
    fn ranges(data: &[u8]) -> Result<Vec<(u32, u32)>, Bad> {
        let mut r = Reader(data);
        let n = r.u16_be()?;
        let mut v = vec![];
        for _ in 0..n {
            let single = r.bool()?;
            let a = u24(&mut r)?;
            v.push((a, if single { a } else { u24(&mut r)? }));
        }
        Ok(v)
    }
    fn acknowledged(&mut self, now: Ms, data: &[u8]) -> Result<(), Bad> {
        for (a, b) in Self::ranges(data)? {
            let numbers: Vec<u32> = if a <= b { self.flying.range(a..=b).map(|f| *f.0).collect() } else { vec![] };
            for n in numbers {
                let Some(f) = self.flying.remove(&n) else { continue };
                self.flying_bytes -= f.bytes;
                if f.tries == 0 {
                    let t = now.saturating_sub(f.sent) as f64;
                    self.rtt_var += ((t - self.rtt).abs() - self.rtt_var) / 4.0;
                    self.rtt += (t - self.rtt) / 8.0;
                }
                let mtu = self.mtu as f64;
                self.window += if self.window < self.slow_start { f.bytes as f64 } else { mtu * f.bytes as f64 / self.window };
                self.window = self.window.min(4e6);
            }
        }
        Ok(())
    }
    fn lost(&mut self, now: Ms, data: &[u8]) -> Result<(), Bad> {
        let mut any = false;
        for (a, b) in Self::ranges(data)? {
            if a <= b {
                for (_, f) in self.flying.range_mut(a..=b) {
                    // sent again by `work`, unless it was sent a moment ago
                    if f.sent + (self.rtt / 2.0) as Ms <= now || f.tries == 0 {
                        f.sent = 0;
                        any = true;
                    }
                }
            }
        }
        if any {
            self.slow_start = (self.window * 0.7).max(16.0 * self.mtu as f64);
            self.window = self.slow_start;
        }
        Ok(())
    }
    fn timeout(&self) -> Ms {
        (self.rtt + 4.0 * self.rtt_var + 30.0).clamp(80.0, 3000.0) as Ms
    }
    fn work(&mut self, now: Ms, to: SocketAddr, out: &mut Vec<(SocketAddr, Vec<u8>)>) {
        for (kind, list) in [(0xc0, &mut self.acks), (0xa0, &mut self.naks)] {
            list.sort_unstable();
            list.dedup();
            let mut ranges: Vec<(u32, u32)> = vec![];
            for n in list.drain(..) {
                match ranges.last_mut() {
                    Some((_, b)) if *b + 1 == n => *b = n,
                    _ => ranges.push((n, n)),
                }
            }
            for part in ranges.chunks((self.mtu - UDP_HEADER - 3) / 7) {
                let mut w = Writer::new();
                w.u8(kind).u16_be(part.len() as u16);
                for &(a, b) in part {
                    w.bool(a == b).u24(a);
                    if a != b {
                        w.u24(b);
                    }
                }
                out.push((to, w.0));
            }
        }
        if now >= self.next_ping && self.closing.is_none() {
            self.next_ping = now + 5000;
            let mut w = Writer::new();
            w.u8(0).i64_be(now as i64);
            self.send(0, w.0);
        }
        // what wasn't acknowledged in time goes out again, with a new number
        let timeout = self.timeout();
        let late: Vec<u32> = self.flying.iter().filter(|(_, f)| f.sent + (timeout << f.tries.min(5)) <= now).map(|f| *f.0).take(64).collect();
        for n in late {
            let Some(f) = self.flying.remove(&n) else { continue };
            if f.sent != 0 && f.tries == 0 {
                self.slow_start = (self.window * 0.5).max(16.0 * self.mtu as f64);
                self.window = self.slow_start;
            }
            self.flying_bytes -= f.bytes;
            self.datagram_out(now, to, f.frames, f.tries + 1, out);
        }
        while self.flying_bytes < self.window as usize && self.flying.len() < WINDOW as usize / 2 && !self.queue.is_empty() {
            let mut size = UDP_HEADER + 4;
            let mut frames = vec![];
            while let Some(f) = self.queue.front()
                && (size + f.size() <= self.mtu || frames.is_empty())
            {
                size += f.size();
                self.queued -= f.size();
                frames.extend(self.queue.pop_front());
            }
            self.datagram_out(now, to, frames, 0, out);
        }
    }
    fn datagram_out(&mut self, now: Ms, to: SocketAddr, mut frames: Vec<Frame>, tries: u32, out: &mut Vec<(SocketAddr, Vec<u8>)>) {
        let mut w = Writer::new();
        w.u8(0x84).u24(self.out_datagram);
        frames.iter().for_each(|f| f.write(&mut w));
        frames.retain(|f| reliable(f.reliability));
        if !frames.is_empty() {
            self.flying_bytes += w.0.len();
            self.flying.insert(self.out_datagram, Flying { sent: now.max(1), tries, bytes: w.0.len(), frames });
        }
        self.out_datagram = (self.out_datagram + 1) & 0xff_ffff;
        out.push((to, w.0));
    }
}
