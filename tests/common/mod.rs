//! The plugin's inside and test clients in one program, with a network between them that can lose, double and swap packets.
#![allow(dead_code)]
use bedrock_client::account::{Account, Service};
use bedrock_client::{Client, Way};
use gourd_geyser::auth::{Secret, ServiceKeys};
use gourd_geyser::java::Java;
use gourd_geyser::nethernet::Tcp;
use gourd_geyser::server::{Do, Join, Server, Settings};
use rand::Rng;
use std::net::SocketAddr;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const SERVER: &str = "192.0.2.1:19132";
pub const ISSUER: &str = "https://login.example/";

pub fn service() -> &'static Service {
    static S: OnceLock<Service> = OnceLock::new();
    S.get_or_init(|| Service::new(ISSUER))
}
pub struct Net {
    pub server: Server,
    pub clients: Vec<(SocketAddr, Client)>,
    start: Instant,
    /// Percent of packets that get lost, and that come twice or late.
    pub trouble: u32,
    late: Vec<(Instant, bool, SocketAddr, Vec<u8>)>,
    /// What the plugin wanted from the game.
    pub done: Vec<Do>,
    addresses: u16,
    /// Makes additional packets for the server from one that a client sent.
    pub attacker: Option<Box<dyn FnMut(&[u8]) -> Vec<Vec<u8>>>>,
    /// The longest time that the server took for one packet.
    pub slowest: Duration,
    pub quiet: bool,
}
impl Net {
    pub fn new(change: impl FnOnce(&mut Settings)) -> Self {
        let mut settings = Settings { debug: true, ..Settings::default() };
        change(&mut settings);
        let time = bedrock_client::account::now();
        let java = Java::new(&|_| vec![], vec![], Default::default());
        let mut server = Server::new(settings, Secret::new(), java.into(), 0, time);
        server.keys = ServiceKeys::read(ISSUER, &service().keys());
        assert!(server.keys.is_some());
        Self {
            server,
            clients: vec![],
            start: Instant::now(),
            trouble: 0,
            late: vec![],
            done: vec![],
            addresses: 0,
            attacker: None,
            slowest: Duration::ZERO,
            quiet: false,
        }
    }
    pub fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
    /// A new one each time, because the server may still send something to the client before.
    fn address(&mut self) -> SocketAddr {
        self.addresses += 1;
        SocketAddr::from(([198, 51, 100, (self.addresses % 250) as u8 + 1], 40000 + self.addresses % 20000))
    }
    pub fn rak(&mut self, account: Account, protocol: u32) -> usize {
        let mut c = Client::rak(account, protocol);
        if let Way::Rak(r) = &mut c.way {
            r.lenient = self.attacker.is_some();
        }
        let at = self.address();
        self.clients.push((at, c));
        self.clients.len() - 1
    }
    /// The status and text of the answer.
    pub fn http(&mut self, from: SocketAddr, request: &str) -> (u16, String) {
        let now = self.now();
        let id = rand::random();
        self.server.tcp_open(now, id, from, Some("10.0.0.5".parse().unwrap()));
        self.server.tcp_data(now, id, request.as_bytes());
        let mut text = String::new();
        for d in self.server.take() {
            match d {
                Do::Tcp(i, Tcp::Send(b)) if i == id => text += std::str::from_utf8(&b).unwrap(),
                d => self.done.push(d),
            }
        }
        self.server.tcp_closed(id);
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or_default();
        (head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0), body.into())
    }
    pub fn post(&mut self, from: SocketAddr, offer: &str) -> (u16, String) {
        let request =
            format!("POST /v1/join/1 HTTP/1.1\r\nHost: {SERVER}\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{offer}", offer.len());
        self.http(from, &request)
    }
    /// Fails with the status if the server doesn't take the offer.
    pub fn web(&mut self, account: Account, protocol: u32) -> Result<usize, u16> {
        let at = self.address();
        let mut c = Client::web(at, account, protocol);
        let Way::Web(w) = &mut c.way else { unreachable!() };
        let (status, answer) = self.post(at, &w.offer.clone());
        if status != 200 {
            return Err(status);
        }
        w.answer(&answer);
        w.lenient = self.attacker.is_some();
        self.clients.push((at, c));
        Ok(self.clients.len() - 1)
    }
    pub fn step(&mut self) {
        let server: SocketAddr = SERVER.parse().unwrap();
        let mut rng = rand::thread_rng();
        let mut way = vec![];
        let mut given_up = vec![];
        for (at, c) in &mut self.clients {
            match catch_unwind(AssertUnwindSafe(|| c.tick(server))) {
                Ok(l) => way.extend(l.into_iter().map(|(_, d)| (true, *at, d))),
                Err(_) if self.attacker.is_some() => given_up.push(*at),
                Err(e) => std::panic::resume_unwind(e),
            }
        }
        let now = self.now();
        self.server.work(now);
        for d in self.server.take() {
            match d {
                Do::Udp(to, d) => way.push((false, to, d)),
                Do::Debug(_) | Do::Log(_) if self.quiet => {}
                Do::Debug(t) => println!("{now:5} {t}"),
                d => {
                    println!("{now:5} {d:?}");
                    self.done.push(d);
                }
            }
        }
        let at = Instant::now();
        for (up, a, d) in way {
            for _ in 0..1 + (rng.gen_range(0..100) < self.trouble / 3) as u32 {
                if rng.gen_range(0..100) >= self.trouble {
                    let wait = if rng.gen_range(0..100) < self.trouble { rng.gen_range(0..60) } else { 0 };
                    self.late.push((at + Duration::from_millis(wait), up, a, d.clone()));
                }
            }
        }
        let (due, late): (Vec<_>, _) = std::mem::take(&mut self.late).into_iter().partition(|l| l.0 <= at);
        self.late = late;
        let attacked = self.attacker.is_some();
        for (_, up, a, d) in due {
            if up {
                for bad in self.attacker.as_mut().map(|f| f(&d)).unwrap_or_default() {
                    self.udp(a, &bad);
                }
                self.udp(a, &d);
            } else if let Some((_, c)) = self.clients.iter_mut().find(|c| c.0 == a) {
                // a client whose connection someone else disturbs may give up
                match attacked {
                    false => c.receive(server, &d),
                    true => given_up.extend(catch_unwind(AssertUnwindSafe(|| c.receive(server, &d))).is_err().then_some(a)),
                }
            }
        }
        self.clients.retain(|c| !given_up.contains(&c.0));
        std::thread::sleep(Duration::from_millis(2));
    }
    pub fn udp(&mut self, from: SocketAddr, data: &[u8]) {
        let start = Instant::now();
        self.server.udp(self.now(), from, data);
        self.slowest = self.slowest.max(start.elapsed());
    }
    #[track_caller]
    pub fn until(&mut self, what: &str, mut ok: impl FnMut(&mut Self) -> bool) {
        let start = Instant::now();
        while !ok(self) {
            assert!(start.elapsed() < Duration::from_secs(40), "waited too long: {what}");
            self.step();
        }
    }
    /// Waits until this many joined, and says how.
    #[track_caller]
    pub fn joined(&mut self, count: usize) -> Vec<Join> {
        let joins = |n: &Self| n.done.iter().filter_map(|d| if let Do::Join(_, j) = d { Some(j.clone()) } else { None }).collect::<Vec<_>>();
        self.until("join", |n| joins(n).len() >= count);
        joins(self)
    }
    /// Waits until the client was thrown out, and makes sure it never joined.
    #[track_caller]
    pub fn refused(&mut self, client: usize) -> String {
        self.until("refusal", |n| n.clients[client].1.bye.is_some());
        assert!(!self.done.iter().any(|d| matches!(d, Do::Join(..))), "it could join: {:?}", self.done);
        self.clients[client].1.bye.clone().unwrap()
    }
}
