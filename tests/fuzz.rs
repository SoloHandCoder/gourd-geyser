//! Nonsense of all kinds. Nothing may crash the plugin or keep it busy, and honest players must still get in afterwards.
//! `FUZZ_SECONDS=600 cargo test --release --test fuzz` tries for longer.
mod common;
use bedrock_client::account::Account;
use bedrock_client::bytes::Out;
use bedrock_client::{Client, Way};
use common::{Net, service};
use gourd_geyser::server::Do;
use rand::rngs::ThreadRng;
use rand::{Rng, RngCore};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

fn time() -> Duration {
    Duration::from_secs(std::env::var("FUZZ_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(6))
}
fn noise(r: &mut ThreadRng, max: usize) -> Vec<u8> {
    let mut b = vec![0; r.gen_range(0..=max)];
    r.fill_bytes(&mut b);
    b
}
/// A packet that is almost right.
fn mutate(r: &mut ThreadRng, d: &[u8]) -> Vec<u8> {
    let mut d = d.to_vec();
    for _ in 0..r.gen_range(1..4) {
        let at = r.gen_range(0..=d.len());
        match r.gen_range(0..7) {
            0 => d.truncate(at),
            1 => drop(d.splice(at..at, noise(r, 20))),
            2 if at < d.len() => d[at] = [0, 1, 127, 128, 254, 255][r.gen_range(0..6)],
            3 if at < d.len() => d[at] ^= 1 << r.gen_range(0..8),
            4 => {
                let end = r.gen_range(at..=d.len());
                let copy = d[at..end].to_vec();
                d.splice(at..at, copy);
            }
            5 => d.iter_mut().skip(at).take(4).for_each(|b| *b = 255),
            _ if at < d.len() => d[at] = r.r#gen(),
            _ => {}
        }
    }
    d.truncate(60_000);
    d
}
fn honest_players_get_in(net: &mut Net) {
    net.attacker = None;
    net.clients.clear();
    net.done.clear();
    // the attacks came from the same addresses, so the limits per address may need a moment
    let start = net.now();
    net.until("the limits to forget", |n| n.now() > start + 3000);
    net.rak(Account::real(service(), "Honest", 1), 2193);
    net.web(Account::real(service(), "Honest too", 2), 2259).unwrap();
    net.joined(2);
    println!("slowest packet: {:?}", net.slowest);
    assert!(net.slowest < Duration::from_millis(500), "one packet took {:?}", net.slowest);
}

#[test]
fn random_packets() {
    let mut net = Net::new(|s| s.debug = false);
    let r = &mut rand::thread_rng();
    let start = Instant::now();
    // first bytes that mean something: RakNet's messages and frames, STUN, DTLS
    let first = [1, 2, 5, 7, 0x80, 0x84, 0x8c, 0xa0, 0xc0, 0, 20, 21, 22, 23, 25, 28, 0x24, 0x3f];
    let magic = [0, 255, 255, 0, 254, 254, 254, 254, 253, 253, 253, 253, 18, 52, 86, 120];
    while start.elapsed() < time() {
        for _ in 0..200 {
            let from = SocketAddr::from(([198, 51, 100, r.gen_range(1..20)], r.gen_range(1..2000)));
            let mut d = noise(r, 1500);
            d.splice(0..0, [first[r.gen_range(0..first.len())]]);
            if r.r#gen() {
                d.splice(1..1, magic);
            }
            net.udp(from, &d);
        }
        net.step();
    }
    assert!(!net.done.iter().any(|d| matches!(d, Do::Join(..))));
    println!("{} connections open", net.server.count());
    honest_players_get_in(&mut net);
}
#[test]
fn almost_right_packets() {
    let mut net = Net::new(|s| s.debug = false);
    net.attacker = Some(Box::new(|d| {
        let r = &mut rand::thread_rng();
        (0..r.gen_range(0..4)).map(|_| mutate(r, d)).collect()
    }));
    let start = Instant::now();
    let mut n = 0;
    while start.elapsed() < time() * 2 {
        for v in [2168, 2193, 2259] {
            n += 1;
            net.rak(Account::real(service(), &format!("A{n}"), 1000 + n), v);
            let _ = net.web(Account::real(service(), &format!("B{n}"), 2000 + n), v);
        }
        let end = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < end {
            net.step();
        }
        net.clients.clear();
    }
    let joined = net.done.iter().filter(|d| matches!(d, Do::Join(..))).count();
    println!("{joined} of {} joined in spite of it", n * 2);
    honest_players_get_in(&mut net);
}
/// The connection is right, but what the game says isn't.
#[test]
fn wrong_game_packets() {
    let mut net = Net::new(|s| s.debug = false);
    let r = &mut rand::thread_rng();
    let start = Instant::now();
    let mut n = 0;
    while start.elapsed() < time() * 2 {
        n += 1;
        let account = Account::real(service(), &format!("C{n}"), 3000 + n);
        let c = if n % 2 == 0 { net.rak(account, 2193) } else { net.web(account, 2259).unwrap() };
        let login = net.clients[c].1.login_packet().0;
        let end = Instant::now() + Duration::from_millis(r.gen_range(50..900));
        while Instant::now() < end {
            let c: &mut Client = &mut net.clients[c].1;
            match r.gen_range(0..12) {
                0 => c.raw(&noise(r, 300)),
                1 => {
                    let id = [1, 3, 4, 8, 129, 193][r.gen_range(0..6)];
                    c.send(id, Out(mutate(r, &login)));
                }
                2 => c.send(r.gen_range(0..1200), Out(noise(r, 400))),
                _ => {}
            }
            net.step();
        }
    }
    honest_players_get_in(&mut net);
}
#[test]
fn wrong_http() {
    let mut net = Net::new(|s| s.debug = false);
    let r = &mut rand::thread_rng();
    let from: SocketAddr = "198.51.100.200:7".parse().unwrap();
    let Way::Web(w) = Client::web(from, Account::real(service(), "Web", 5), 2259).way else { panic!() };
    let offer = w.offer.clone();
    let right = format!("POST /v1/join/1 HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{offer}", offer.len()).into_bytes();
    let start = Instant::now();
    let mut slowest = Duration::ZERO;
    while start.elapsed() < time() {
        let id = r.gen_range(0..40);
        let now = net.now();
        let one = Instant::now();
        match r.gen_range(0..6) {
            0 => net.server.tcp_open(now, id, from, None),
            1 => net.server.tcp_closed(id),
            2 => net.server.tcp_data(now, id, &noise(r, 3000)),
            3 => net.server.tcp_data(now, id, &right[..r.gen_range(0..right.len())]),
            _ => net.server.tcp_data(now, id, &mutate(r, &right)),
        }
        slowest = slowest.max(one.elapsed());
        net.server.take();
    }
    println!("slowest request: {slowest:?}");
    assert!(slowest < Duration::from_millis(500));
    (0..40).for_each(|id| net.server.tcp_closed(id));
    honest_players_get_in(&mut net);
}
