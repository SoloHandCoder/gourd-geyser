//! A RakNet client after the description at wiki.vg ("Raknet Protocol").
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::time::{Duration, Instant};

const MAGIC: &[u8] = b"\x00\xff\xff\x00\xfe\xfe\xfe\xfe\xfd\xfd\xfd\xfd\x12\x34\x56\x78";

#[derive(PartialEq, Debug)]
enum Stage {
    One(u32),
    Two { cookie: Option<[u8; 4]>, mtu: u16 },
    Request,
    Open,
}
pub struct Rak {
    stage: Stage,
    last_try: Option<Instant>,
    pub out: Vec<Vec<u8>>,
    pub messages: VecDeque<Vec<u8>>,
    pub closed: bool,
    guid: [u8; 8],
    mtu: usize,
    datagram: u32,
    reliable: u32,
    order: u32,
    split: u16,
    unacked: BTreeMap<u32, (Instant, Vec<Vec<u8>>)>,
    waiting: VecDeque<Vec<u8>>,
    got_datagrams: BTreeSet<u32>,
    acks: Vec<u32>,
    highest: i64,
    got_reliable: BTreeSet<u32>,
    next_order: u32,
    held: BTreeMap<u32, Vec<u8>>,
    parts: HashMap<u16, BTreeMap<u32, Vec<u8>>>,
    /// Messages for the game from before the connection stood.
    early: Vec<Vec<u8>>,
    /// Someone else sends packets in our name, so the server's answers can be nonsense.
    pub lenient: bool,
}
fn three(v: u32) -> [u8; 3] {
    [v as u8, (v >> 8) as u8, (v >> 16) as u8]
}
fn un3(b: &[u8]) -> u32 {
    b[0] as u32 + b[1] as u32 * 256 + b[2] as u32 * 65536
}
fn address() -> Vec<u8> {
    vec![4, !192, !0, !2, !1, 0x4a, 0xbc]
}
impl Default for Rak {
    fn default() -> Self {
        Self {
            stage: Stage::One(0),
            last_try: None,
            out: vec![],
            messages: VecDeque::new(),
            closed: false,
            guid: rand::random(),
            mtu: 1400,
            datagram: 0,
            reliable: 0,
            order: 0,
            split: 0,
            unacked: BTreeMap::new(),
            waiting: VecDeque::new(),
            got_datagrams: BTreeSet::new(),
            acks: vec![],
            highest: -1,
            got_reliable: BTreeSet::new(),
            next_order: 0,
            held: BTreeMap::new(),
            parts: HashMap::new(),
            early: vec![],
            lenient: false,
        }
    }
}
pub fn ping() -> Vec<u8> {
    [&[1][..], &7u64.to_be_bytes(), MAGIC, &[0; 8]].concat()
}
/// The text in the answer to a ping.
pub fn pong(b: &[u8]) -> String {
    assert!(b[0] == 0x1c && b[1..9] == 7u64.to_be_bytes() && &b[17..33] == MAGIC);
    assert_eq!(b.len() - 35, u16::from_be_bytes([b[33], b[34]]) as usize);
    String::from_utf8(b[35..].to_vec()).unwrap()
}
impl Rak {
    pub fn is_open(&self) -> bool {
        self.stage == Stage::Open
    }
    /// Sends a message for the game.
    pub fn send(&mut self, m: &[u8]) {
        let m = [&[0xfe], m].concat();
        if self.is_open() { self.queue(m) } else { self.early.push(m) }
    }
    fn queue(&mut self, m: Vec<u8>) {
        let room = self.mtu - 60;
        let count = m.len().div_ceil(room);
        self.split = self.split.wrapping_add(1);
        for (i, part) in m.chunks(room).enumerate() {
            let mut f = vec![if count > 1 { 0x70 } else { 0x60 }];
            f.extend(((part.len() * 8) as u16).to_be_bytes());
            f.extend(three(self.reliable));
            self.reliable += 1;
            f.extend(three(self.order));
            f.push(0);
            if count > 1 {
                f.extend((count as u32).to_be_bytes());
                f.extend(self.split.to_be_bytes());
                f.extend((i as u32).to_be_bytes());
            }
            f.extend(part);
            self.waiting.push_back(f);
        }
        self.order += 1;
    }
    fn datagram(&mut self, frames: Vec<Vec<u8>>) {
        self.out.push([&[0x84][..], &three(self.datagram), &frames.concat()].concat());
        self.unacked.insert(self.datagram, (Instant::now(), frames));
        self.datagram += 1;
    }
    pub fn tick(&mut self) {
        let now = Instant::now();
        if !matches!(self.stage, Stage::Open | Stage::Request) && self.last_try.is_none_or(|t| now - t > Duration::from_millis(300)) {
            self.last_try = Some(now);
            self.out.push(match &mut self.stage {
                Stage::One(n) => {
                    // real clients try smaller and smaller packets
                    let mtu = [1492, 1200, 576][(*n as usize / 4).min(2)];
                    *n += 1;
                    let mut b = [&[5][..], MAGIC, &[11]].concat();
                    b.resize(mtu - 28, 0);
                    b
                }
                Stage::Two { cookie, mtu } => {
                    let mut b = [&[7][..], MAGIC].concat();
                    if let Some(c) = cookie {
                        b.extend(*c);
                        b.push(0);
                    }
                    b.extend(address());
                    b.extend(mtu.to_be_bytes());
                    b.extend(self.guid);
                    b
                }
                _ => unreachable!(),
            });
        }
        if !self.acks.is_empty() {
            let list = std::mem::take(&mut self.acks);
            let mut b = [&[0xc0][..], &(list.len() as u16).to_be_bytes()].concat();
            for n in list {
                b.push(1);
                b.extend(three(n));
            }
            self.out.push(b);
        }
        let late: Vec<u32> = self.unacked.iter().filter(|(_, u)| now - u.0 > Duration::from_millis(250)).map(|u| *u.0).take(20).collect();
        for n in late {
            let (_, frames) = self.unacked.remove(&n).unwrap();
            self.datagram(frames);
        }
        while self.unacked.len() < 64 && !self.waiting.is_empty() {
            let (mut frames, mut size) = (vec![], 4);
            while let Some(f) = self.waiting.front()
                && size + f.len() <= self.mtu - 28
            {
                size += f.len();
                frames.extend(self.waiting.pop_front());
            }
            self.datagram(frames);
        }
    }
    pub fn receive(&mut self, b: &[u8]) {
        match b[0] {
            6 if matches!(self.stage, Stage::One(_)) => {
                assert_eq!(&b[1..17], MAGIC);
                let cookie = (b[25] == 1).then(|| b[26..30].try_into().unwrap());
                let mtu = u16::from_be_bytes(b[b.len() - 2..].try_into().unwrap());
                assert_eq!(b.len(), if cookie.is_some() { 32 } else { 28 });
                self.stage = Stage::Two { cookie, mtu };
                self.last_try = None;
            }
            8 if matches!(self.stage, Stage::Two { .. }) => {
                assert_eq!(&b[1..17], MAGIC);
                // guid, our address, MTU, no encryption
                assert_eq!((b.len(), b[25], b[34]), (35, 4, 0));
                self.mtu = u16::from_be_bytes([b[32], b[33]]) as usize;
                self.stage = Stage::Request;
                self.queue([&[9][..], &self.guid, &5u64.to_be_bytes(), &[0]].concat());
            }
            0x19 | 0x14 => self.closed = true,
            0xc0..=0xdf | 0xa0..=0xbf => {
                let n = u16::from_be_bytes([b[1], b[2]]);
                let mut at = 3;
                for _ in 0..n {
                    let first = un3(&b[at + 1..]);
                    let last = if b[at] == 1 { first } else { un3(&b[at + 4..]) };
                    at += if b[at] == 1 { 4 } else { 7 };
                    assert!(self.lenient || first <= last && last < self.datagram, "it confirmed {first} to {last}, but {} were sent", self.datagram);
                    for i in first..=last.min(first + 1000) {
                        let u = self.unacked.remove(&i);
                        if let (Some((_, frames)), 0xa0..=0xbf) = (u, b[0]) {
                            self.datagram(frames);
                        }
                    }
                }
                assert_eq!(at, b.len());
            }
            0x80..=0x9f => {
                let n = un3(&b[1..]);
                self.acks.push(n);
                self.highest = self.highest.max(n as i64);
                if !self.got_datagrams.insert(n) {
                    return;
                }
                let mut at = 4;
                while at < b.len() {
                    at = self.frame(b, at);
                }
            }
            // the same answer again, or one to the server list
            6 | 8 | 0x1c => {}
            _ if self.lenient => {}
            x => panic!("unknown RakNet packet {x:#x}"),
        }
    }
    fn frame(&mut self, b: &[u8], mut at: usize) -> usize {
        let (kind, split) = (b[at] >> 5, b[at] & 16 != 0);
        let size = u16::from_be_bytes([b[at + 1], b[at + 2]]) as usize / 8;
        at += 3;
        let (mut order, mut fresh) = (None, true);
        if (2..=4).contains(&kind) {
            fresh = self.got_reliable.insert(un3(&b[at..]));
            at += 3;
        }
        assert!(kind != 1 && kind != 4 && kind < 5, "this client doesn't know reliability {kind}");
        if kind == 3 {
            order = Some(un3(&b[at..]));
            assert_eq!(b[at + 3], 0, "channel");
            at += 4;
        }
        let mut part = None;
        if split {
            let int = |i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap());
            part = Some((int(at), u16::from_be_bytes([b[at + 4], b[at + 5]]), int(at + 6)));
            at += 10;
        }
        let mut data = b[at..at + size].to_vec();
        at += size;
        if !fresh {
            return at;
        }
        if let Some((count, id, i)) = part {
            let all = self.parts.entry(id).or_default();
            all.insert(i, data);
            if all.len() < count as usize {
                return at;
            }
            data = self.parts.remove(&id).unwrap().into_values().collect::<Vec<_>>().concat();
        }
        match order {
            Some(o) => {
                self.held.insert(o, data);
                while let Some(m) = self.held.remove(&self.next_order) {
                    self.next_order += 1;
                    self.message(m);
                }
            }
            None => self.message(data),
        }
        at
    }
    fn message(&mut self, m: Vec<u8>) {
        match m[0] {
            0x10 => {
                // its answer: our address, an index, ten addresses, two times
                assert_eq!((m[1], m.len()), (4, 1 + 7 + 2 + m.len() - 26 + 16));
                assert_eq!(m[m.len() - 16..m.len() - 8], 5u64.to_be_bytes());
                let mut b = vec![0x13];
                (0..11).for_each(|_| b.extend(address()));
                b.extend([0; 16]);
                self.queue(b);
                self.stage = Stage::Open;
                std::mem::take(&mut self.early).into_iter().for_each(|m| self.queue(m));
            }
            0 => self.queue([&[3][..], &m[1..9], &[0; 8]].concat()),
            3 => {}
            0x15 => self.closed = true,
            0xfe => self.messages.push_back(m[1..].to_vec()),
            x => panic!("unknown message {x:#x}"),
        }
    }
    pub fn hang_up(&mut self) {
        self.queue(vec![0x15]);
    }
}
