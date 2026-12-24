//! A real Gourd server with the plugin in it, and Bedrock clients that reach it over real sockets.
use bedrock_client::account::{Account, Service};
use bedrock_client::bytes::Out;
use bedrock_client::world::{Item, World};
use bedrock_client::{Client, Way};
use gourd_bot::TestServer;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

const TARGET: &str = "wasm32-unknown-unknown";
/// A busy computer can be slow.
const PATIENCE: Duration = Duration::from_secs(40);
/// All versions with their own protocol, newest first. The last three connect over RakNet, the others over NetherNet.
pub const VERSIONS: [u32; 5] = [2259, 2225, 2193, 2169, 2168];

/// Builds the plugin once and returns the file.
pub fn built() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let target = dir.join("target");
        let args = ["build", "--release", "--target", TARGET];
        let out = Command::new(env!("CARGO")).args(args).current_dir(&dir).env("CARGO_TARGET_DIR", &target).output().unwrap();
        let log = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{log}\nThis may help: rustup target add {TARGET}");
        target.join(TARGET).join("release/gourd_geyser.wasm")
    })
}

/// A made-up Microsoft on this computer, which knows one key.
pub fn service() -> &'static (Service, SocketAddr) {
    static S: OnceLock<(Service, SocketAddr)> = OnceLock::new();
    S.get_or_init(|| {
        let web = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = web.local_addr().unwrap();
        let s = Service::new("https://login.example/");
        let discovery = serde_json::json!({ "result": { "serviceEnvironments": { "auth": { "prod": { "serviceUri": format!("http://{at}") } } } } });
        let configuration = serde_json::json!({ "issuer": s.issuer, "jwks_uri": format!("http://{at}/keys") });
        let keys = s.keys();
        std::thread::spawn(move || {
            for mut c in web.incoming().flatten() {
                let mut first = String::new();
                let mut lines = BufReader::new(c.try_clone().unwrap());
                let _ = lines.read_line(&mut first);
                let mut more = String::new();
                while lines.read_line(&mut more).is_ok_and(|n| n > 2) {
                    more.clear();
                }
                let body = match first.split(' ').nth(1) {
                    Some("/discovery") => discovery.to_string(),
                    Some("/keys") => keys.clone(),
                    _ => configuration.to_string(),
                };
                let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        (s, at)
    })
}

/// A server with the plugin.
pub struct Host {
    pub server: TestServer,
    pub dir: PathBuf,
    pub port: u16,
}
pub fn host() -> Host {
    host_with("", |_| {})
}
/// Starts one, with these lines in the plugin's `config.toml`, and changes in the server's settings.
pub fn host_with(config: &str, change: impl FnOnce(&mut gourd_server::Config)) -> Host {
    // a port that is free for UDP and TCP
    let port = loop {
        let u = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = u.local_addr().unwrap().port();
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            break port;
        }
    };
    host_at(port, config, change)
}
pub fn host_at(port: u16, config: &str, change: impl FnOnce(&mut gourd_server::Config)) -> Host {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    // what the server says is shown with a test that fails
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("gourd-geyser-{}-{number}", std::process::id()));
    std::fs::create_dir_all(dir.join("Geyser")).unwrap();
    std::fs::copy(built(), dir.join("gourd_geyser.wasm")).unwrap();
    let web = service().1;
    let own = format!("port = {port}\ndebug = true\ndiscovery_url = \"http://{web}/discovery\"\n{config}\n");
    std::fs::write(dir.join("Geyser/config.toml"), own).unwrap();
    let server = TestServer::start(|c| {
        c.plugin_dir = dir.to_string_lossy().into_owned();
        let permits = format!("listen = [\"udp:{port}\", \"tcp:{port}\"]\nconnect = [\"{web}\"]\nvirtual_players = true");
        c.plugins.insert("Geyser".into(), permits.parse::<toml::Table>().unwrap().into());
        // the test clients don't care about gravity
        c.allow_flight = true;
        change(c);
    });
    Host { server, dir, port }
}
impl Drop for Host {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Bits of what the player does in a tick.
pub mod key {
    pub const JUMPING: u32 = 6;
    pub const START_SPRINTING: u32 = 25;
    pub const START_SNEAKING: u32 = 27;
    pub const STOP_SNEAKING: u32 = 28;
    pub const TELEPORTED: u32 = 37;
    pub const MISSED_SWING: u32 = 39;
    pub const START_FLYING: u32 = 42;
    pub const STOP_FLYING: u32 = 43;
    pub const IN_VEHICLE: u32 = 45;
    pub const ON_FLOOR: u32 = 50;
}

/// A Bedrock player.
pub struct Phone {
    pub client: Client,
    pub world: World,
    udp: UdpSocket,
    server: SocketAddr,
    started: bool,
    last: Instant,
    tick: u64,
    moves: u32,
    /// What it does in the next tick.
    pub keys: Vec<u32>,
    pub blocks: Vec<(i64, [i64; 3], i64)>,
    pub request: Option<Out>,
    pub fall: f32,
    pub air: bool,
    /// Doesn't send where it is.
    pub still: bool,
    pub vehicle: Option<([f32; 2], u64)>,
    requests: i64,
}
static XUID: AtomicU64 = AtomicU64::new(2_535_400_000_000_001);
impl Phone {
    /// Joins with a new, confirmed account and waits until the world is there.
    pub fn join(h: &Host, name: &str, protocol: u32) -> Self {
        let mut p = Self::connect(h, Account::real(&service().0, name, XUID.fetch_add(1, Ordering::Relaxed)), protocol);
        p.enter();
        p
    }
    #[track_caller]
    pub fn enter(&mut self) {
        self.until("spawn", |p| p.started && p.world.moves > 0);
        let at = self.world.pos;
        self.until("the ground", |p| p.world.chunks.get(&(at[0] as i64 >> 4, at[2] as i64 >> 4)).is_some_and(|c| !c.sections.is_empty()));
    }
    pub fn connect(h: &Host, account: Account, protocol: u32) -> Self {
        let server = SocketAddr::from(([127, 0, 0, 1], h.port));
        // the plugin needs a moment until it has Microsoft's keys
        for _ in 0..100 {
            match Self::try_connect(server, account.clone(), protocol) {
                Ok(p) => return p,
                Err(403) => panic!("the server refuses the account"),
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        panic!("no connection")
    }
    /// Fails with the number of the HTTP answer, or with 0.
    pub fn try_connect(server: SocketAddr, mut account: Account, protocol: u32) -> Result<Self, u16> {
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        udp.set_nonblocking(true).unwrap();
        // the join status tells us that the plugin is ready
        let (code, _) = http(server, "GET /v1/join HTTP/1.1\r\nHost: x\r\n\r\n").ok_or(0u16)?;
        if code != 200 {
            return Err(code);
        }
        let version = match protocol {
            2168 => "1.26.40",
            2169 => "1.26.45",
            2193 => "26.52",
            2225 => "26.66",
            _ => "26.71",
        };
        account.client["GameVersion"] = version.into();
        let client = if protocol >= 2225 {
            let mut c = Client::web(udp.local_addr().unwrap(), account, protocol);
            let Way::Web(w) = &mut c.way else { unreachable!() };
            let head = format!("POST /v1/join/1 HTTP/1.1\r\nHost: x\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n", w.offer.len());
            let (code, answer) = http(server, &(head + &w.offer)).ok_or(0u16)?;
            if code != 200 {
                return Err(code);
            }
            w.answer(&answer);
            c
        } else {
            Client::rak(account, protocol)
        };
        let world = World { protocol, ..World::default() };
        Ok(Self {
            client,
            world,
            udp,
            server,
            started: false,
            last: Instant::now(),
            tick: 0,
            moves: 0,
            keys: vec![],
            blocks: vec![],
            request: None,
            fall: -0.08,
            air: false,
            still: false,
            vehicle: None,
            requests: -1,
        })
    }
    pub fn step(&mut self) {
        let mut buf = [0; 65536];
        while let Ok((n, from)) = self.udp.recv_from(&mut buf) {
            self.client.receive(from, &buf[..n]);
        }
        for (to, d) in self.client.tick(self.server) {
            let _ = self.udp.send_to(&d, to);
        }
        while let Some((id, body)) = self.client.inbox.pop_front() {
            self.world.take(id, &body);
            match id {
                11 => {
                    self.client.send(69, Out::default().zig(12).byte(12));
                    self.started = true;
                }
                2 if self.world.status.last() == Some(&3) => {
                    self.client.send(113, Out::default().num(self.world.me));
                }
                // says that it arrived
                61 => self.action(14),
                _ => {}
            }
        }
        if self.started && !self.still && self.last.elapsed() >= Duration::from_millis(50) {
            self.last = Instant::now();
            self.input();
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    /// One tick of the game.
    fn input(&mut self) {
        self.tick += 1;
        let w = &self.world;
        let old = w.protocol < 2193;
        let mut keys = std::mem::take(&mut self.keys);
        if !self.air {
            keys.push(key::ON_FLOOR);
        }
        if w.moves != self.moves {
            self.moves = w.moves;
            keys.push(key::TELEPORTED);
        }
        let request = self.request.take();
        let blocks = std::mem::take(&mut self.blocks);
        if request.is_some() {
            keys.push(36);
        }
        if !blocks.is_empty() {
            keys.push(35);
        }
        let [pitch, yaw, head] = w.turn;
        let o = Out::default().floats(&[pitch, yaw]).floats(&w.pos).floats(&[0.0, 0.0]).float(head);
        let o = if old { o.yes(true) } else { o };
        let o = keys.iter().fold(o.num(keys.len() as u64), |o, k| o.zig(*k as i64));
        // touch, normal, touch
        let o = o.num(2).num(0).zig(0).floats(&[pitch, yaw]).num(self.tick).floats(&[0.0, self.fall, 0.0]);
        let maybe = |o: Out, there: bool| if old { o.yes(true).yes(there) } else { o.yes(there) };
        let o = maybe(o, false);
        let o = maybe(o, request.is_some()).raw(&request.unwrap_or_default().0);
        let mut o = maybe(o, !blocks.is_empty());
        if !blocks.is_empty() {
            let one = |o: Out, (what, at, face): &(i64, [i64; 3], i64)| o.zig(*what).zig(at[0]).zig(at[1]).zig(at[2]).zig(*face);
            o = blocks.iter().fold(o.num(blocks.len() as u64), one);
        }
        let v = self.vehicle;
        let o = maybe(o, v.is_some()).floats(v.map_or(&[][..], |_| &[0.0, 0.0]).iter().zip(v.unwrap_or_default().0).map(|z| z.1).collect::<Vec<_>>().as_slice());
        let o = maybe(o, v.is_some());
        let o = if let Some((_, id)) = v { o.zig(id as i64) } else { o };
        let o = o.floats(&[0.0, 0.0]).floats(&[0.0, 0.0, 1.0]).floats(&[0.0, 0.0]);
        self.client.send(144, o);
    }
    #[track_caller]
    pub fn until(&mut self, what: &str, mut ok: impl FnMut(&mut Self) -> bool) {
        let start = Instant::now();
        while !ok(self) {
            assert!(self.client.bye.is_none(), "thrown out while waiting for {what}: {:?}", self.client.bye);
            assert!(!self.client.is_closed(), "disconnected while waiting for {what}");
            if start.elapsed() > PATIENCE {
                self.dump();
                let w = &self.world;
                panic!(
                    "waited too long for {what}; at {:?}, packets {:?}, texts {:?}, sounds {:?}, answers {:?}",
                    w.pos, w.count, w.texts, w.sounds, w.answers
                );
            }
            self.step();
        }
    }
    /// Lets some ticks pass.
    pub fn ticks(&mut self, n: u64) {
        let end = self.tick + n;
        self.until("time", |p| p.tick >= end);
    }
    /// Everything the server did before this is here afterwards.
    #[track_caller]
    pub fn sync(&mut self) {
        static N: AtomicU32 = AtomicU32::new(0);
        let word = format!("sync{}", N.fetch_add(1, Ordering::Relaxed));
        self.command(&format!("tellraw @s \"{word}\""));
        self.until("the answer to a command", |p| p.world.heard(&word));
        self.world.texts.retain(|t| !t.1.contains(&word));
    }
    /// The same for players who can't use `/tellraw`.
    #[track_caller]
    pub fn sync_by_chat(&mut self) {
        self.command("me was here");
        self.until("the answer to a command", |p| p.world.heard("was here"));
    }
    pub fn action(&mut self, what: i64) {
        let o = Out::default().num(self.world.me).zig(what);
        self.client.send(36, (0..7).fold(o, |o, _| o.zig(0)));
    }
    pub fn chat(&mut self, text: &str) {
        let o = Out::default().yes(false).byte(1).byte(1).text(&self.world.players.values().next().map_or("x", |p| &p.0).to_owned()).text(text);
        self.client.send(9, o.text("").text("").yes(false));
    }
    pub fn command(&mut self, text: &str) {
        let o = Out::default().text(&format!("/{text}")).text("player").raw(&[0; 16]).text("").long(0).yes(false).text("latest");
        self.client.send(77, o);
    }
    /// Walks somewhere, with steps that a server believes.
    #[track_caller]
    pub fn walk(&mut self, to: [f32; 3]) {
        loop {
            let from = self.world.feet();
            let d: [f32; 3] = std::array::from_fn(|i| to[i] - from[i]);
            let far = d.iter().map(|c| c * c).sum::<f32>().sqrt();
            let part = if far < 0.2 { 1.0 } else { 0.2 / far };
            for i in 0..3 {
                self.world.pos[i] += d[i] * part;
            }
            self.ticks(1);
            if part == 1.0 {
                return;
            }
        }
    }
    pub fn look(&mut self, yaw: f32, pitch: f32) {
        self.world.turn = [pitch, yaw, yaw];
        self.ticks(1);
    }
    pub fn held(&self) -> Item {
        self.world.slot(0, self.world.held as u64)
    }
    pub fn select(&mut self, slot: u8) {
        self.world.held = slot;
        let o = self.held().write(Out::default().num(self.world.me));
        self.client.send(31, o.byte(slot).byte(slot).byte(0));
    }
    /// Uses an item: on a block (0) or in the air (1).
    pub fn use_item(&mut self, action: i64, at: [i64; 3], face: u8, click: [f32; 3]) {
        let v = self.world.protocol;
        let item = self.held();
        let block = self.world.block(at, 0).unwrap_or(0);
        let o = Out::default().zig(0);
        let o = if v < 2193 { o.yes(false).yes(true).num(2).yes(true).num(0) } else { o.yes(false).num(2).num(0) };
        let o = o.zig(action).byte(1).zig(at[0]).zig(at[1]).zig(at[2]).byte(face).zig(self.world.held as i64);
        let o = if v >= 2193 { o.byte(0) } else { o };
        let o = item.write(o).floats(&self.world.pos).floats(&click).num(block as u64).byte(1).byte(0);
        self.client.send(30, o);
    }
    /// 0: right click, 1: hit
    pub fn use_on(&mut self, who: u64, action: i64) {
        let v = self.world.protocol;
        let item = self.held();
        let o = Out::default().zig(0);
        let o = if v < 2193 { o.yes(false).yes(true).num(3).yes(true).num(0) } else { o.yes(false).num(3).num(0) };
        let o = o.num(who).zig(action).zig(self.world.held as i64);
        let o = if v >= 2225 { o.byte(0) } else { o };
        let o = item.write(o).floats(&self.world.pos).floats(&[0.0, 1.0, 0.0]);
        self.client.send(30, o);
    }
    /// 0: let go of a bow, 1: eat up
    pub fn release(&mut self, action: i64) {
        let v = self.world.protocol;
        let item = self.held();
        let o = Out::default().zig(0);
        let o = if v < 2193 { o.yes(false).yes(true).num(4).yes(true).num(0) } else { o.yes(false).num(4).num(0) };
        let o = item.write(o.zig(action).zig(self.world.held as i64)).floats(&self.world.pos);
        let o = if v >= 2225 { o.byte(0) } else { o };
        self.client.send(30, o);
    }
    /// Asks for changes in the inventory, and says if they were made.
    #[track_caller]
    pub fn ask(&mut self, actions: &[Out]) -> bool {
        self.requests -= 2;
        let id = self.requests;
        let o = actions.iter().fold(Out::default().num(1).zig(id).num(actions.len() as u64), |o, a| o.raw(&a.0));
        self.client.send(147, o.num(0).int(-1));
        self.until("the answer to a request", |p| p.world.answers.iter().any(|a| a.0 == id));
        self.world.answers.iter().find(|a| a.0 == id).unwrap().1 == 0
    }
    pub fn close(&mut self, window: u8) {
        self.client.send(47, Out::default().byte(window).byte(255).yes(false));
    }
    /// Makes place for the next one.
    pub fn leave(mut self) {
        self.command("kick @s");
        self.farewell();
    }
    /// Waits for goodbye.
    #[track_caller]
    pub fn farewell(&mut self) -> String {
        let start = Instant::now();
        while self.client.bye.is_none() {
            assert!(start.elapsed() < PATIENCE, "nobody said goodbye");
            self.step();
        }
        self.client.bye.clone().unwrap()
    }
    /// Writes all packets into a file, if `DUMP` names a folder. Then other programs can read them, too.
    pub fn dump(&self) {
        let Ok(dir) = std::env::var("DUMP") else { return };
        static N: AtomicU32 = AtomicU32::new(0);
        let name = format!("{}-{}-{}.txt", self.world.protocol, std::process::id(), N.fetch_add(1, Ordering::Relaxed));
        for (kind, list) in [("", &self.client.seen), ("sent-", &self.client.sent)] {
            let mut text = String::new();
            for (id, body) in list {
                let hex: String = body.iter().map(|b| format!("{b:02x}")).collect();
                text += &format!("{} {id} {hex}\n", self.world.protocol);
            }
            std::fs::write(Path::new(&dir).join(format!("{kind}{name}")), text).unwrap();
        }
    }
}
impl Drop for Phone {
    fn drop(&mut self) {
        self.dump();
    }
}
/// A place in the inventory: number of the kind of place, slot, number of the stack.
pub fn at(kind: u8, slot: u8, item: &Item) -> Out {
    Out::default().byte(kind).yes(false).byte(slot).int(item.net.unwrap_or(0) as i32)
}
/// Moves items: 0 take, 1 place.
pub fn shift(kind: u8, count: u8, from: Out, to: Out) -> Out {
    Out::default().num(kind as u64).byte(kind).byte(count).raw(&from.0).raw(&to.0)
}

/// Sends a request and reads the whole answer.
pub fn http(server: SocketAddr, request: &str) -> Option<(u16, String)> {
    let mut c = TcpStream::connect(server).ok()?;
    c.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    c.write_all(request.as_bytes()).ok()?;
    let mut all = vec![];
    let mut buf = [0; 4096];
    loop {
        let n = c.read(&mut buf).ok()?;
        all.extend(&buf[..n]);
        let text = String::from_utf8_lossy(&all).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:")?.trim().parse::<usize>().ok()).unwrap_or(0);
            if body.len() >= length || n == 0 {
                return Some((head.split(' ').nth(1)?.parse().ok()?, body.to_owned()));
            }
        } else if n == 0 {
            return None;
        }
    }
}
/// Another number of the same request form: asks for an action with one byte in front, such as dropping.
pub fn act(kind: u8) -> Out {
    Out::default().num(kind as u64).byte(kind)
}
/// Names of the places in requests.
pub mod place {
    pub const ARMOR: u8 = 6;
    pub const WINDOW: u8 = 7;
    pub const GRID: u8 = 13;
    pub const PACK: u8 = 12;
    pub const HOTBAR: u8 = 28;
    pub const CURSOR: u8 = 59;
    pub const MADE: u8 = 60;
}
impl Phone {
    /// Asks the server if a player has an item in a slot such as `hotbar.0`. The client's own view doesn't matter.
    #[track_caller]
    pub fn has(&mut self, slot: &str, item: &str) -> bool {
        self.asks(&format!("items entity @s {slot} {item}"))
    }
    /// Whether a condition of `/execute if` is true.
    #[track_caller]
    pub fn asks(&mut self, condition: &str) -> bool {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        self.command(&format!("execute if {condition} run tellraw @s \"yes{n}.\""));
        self.command(&format!("execute unless {condition} run tellraw @s \"no{n}.\""));
        let (yes, no) = (format!("yes{n}."), format!("no{n}."));
        self.until(condition, |p| p.world.heard(&yes) || p.world.heard(&no));
        self.world.heard(&yes)
    }
    /// The block that a command puts somewhere, as this client sees it.
    #[track_caller]
    pub fn set_block(&mut self, at: [i64; 3], what: &str) -> u32 {
        self.world.changed.remove(&at);
        self.command(&format!("setblock {} {} {} {what}", at[0], at[1], at[2]));
        self.until(what, |p| p.world.changed.contains_key(&at));
        self.world.changed[&at]
    }
    /// Where the player stands.
    pub fn floor(&self) -> [i64; 3] {
        self.world.feet().map(|c| c.floor() as i64)
    }
    /// Gives an item and waits for it.
    #[track_caller]
    pub fn give(&mut self, what: &str) {
        self.command(&format!("give @s {what}"));
        self.sync();
        self.ticks(2);
    }
    /// Uses a block with nothing special.
    pub fn touch(&mut self, at: [i64; 3]) {
        self.use_item(0, at, 1, [0.5, 1.0, 0.5]);
    }
    #[track_caller]
    pub fn open(&mut self, at: [i64; 3]) -> u8 {
        self.touch(at);
        self.until("a window", |p| p.world.window.is_some());
        self.ticks(2);
        self.world.window.unwrap().0
    }
    #[track_caller]
    pub fn close_it(&mut self) {
        let w = self.world.window.expect("no window").0;
        self.close(w);
        self.until("the window to close", |p| p.world.window.is_none());
        self.sync();
    }
}
