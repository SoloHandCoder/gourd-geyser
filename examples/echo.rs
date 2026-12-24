//! The connections without the server around them: sends every message back. For trying other WebRTC and RakNet clients:
//! `cargo run --release --example echo 25722`, see tools/check_aiortc.py. A second number
//! says how many percent of all packets shall get lost on purpose.
use gourd_geyser::{auth::Secret, nethernet, raknet};
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn main() -> std::io::Result<()> {
    let port = std::env::args().nth(1).and_then(|p| p.parse().ok()).unwrap_or(25722);
    let loss = std::env::args().nth(2).and_then(|p| p.parse().ok()).unwrap_or(0u8);
    let lost = || u32::from_le_bytes(gourd_geyser::host::random()) % 100 < loss as u32;
    let at = SocketAddr::from(([0, 0, 0, 0], port));
    let udp = UdpSocket::bind(at)?;
    udp.set_read_timeout(Some(Duration::from_millis(5)))?;
    let listener = TcpListener::bind(at)?;
    listener.set_nonblocking(true)?;
    let (mut rak, mut net) = (raknet::RakNet::new(), nethernet::NetherNet::new(Secret::new()));
    rak.status = format!("MCPE;Echo;2259;26.70;0;1;{};Echo;Survival;1;{port};{port};", rak.guid());
    let mut tcp = HashMap::<u32, TcpStream>::new();
    let (mut next, start) = (0, Instant::now());
    let mut buffer = [0; 65536];
    loop {
        let now = start.elapsed().as_millis() as u64;
        if let Ok((n, from)) = udp.recv_from(&mut buffer)
            && !lost()
        {
            let b = &buffer[..n];
            let r = if nethernet::is_stun(b) || nethernet::is_dtls(b) { net.receive(now, from, b) } else { rak.receive(now, from, b) };
            if let Err(e) = r {
                println!("{from}: {e}");
            }
        }
        while let Ok((s, from)) = listener.accept() {
            s.set_nonblocking(true)?;
            next += 1;
            if net.tcp_open(now, next, from, s.local_addr().ok().map(|a| a.ip())) {
                tcp.insert(next, s);
            }
        }
        let mut gone = vec![];
        for (id, s) in &mut tcp {
            let mut b = [0; 4096];
            let n = match s.read(&mut b) {
                Err(e) if e.kind() == ErrorKind::WouldBlock => continue,
                Ok(n) if n > 0 => n,
                _ => {
                    gone.push(*id);
                    continue;
                }
            };
            let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
            let rules = nethernet::Rules { keys: None, verify: false, time, status: "{\"name\":\"Echo\"}", port, addresses: &[], name: "echo" };
            for a in net.tcp_data(now, *id, &b[..n], &rules) {
                match a {
                    nethernet::Tcp::Send(d) => s.write_all(&d)?,
                    nethernet::Tcp::Close => gone.push(*id),
                }
            }
        }
        for id in gone {
            tcp.remove(&id);
            net.tcp_closed(id);
        }
        while let Some(e) = net.event() {
            match e {
                nethernet::Event::Message(id, m) => net.send(id, &m),
                e => println!("{e:?}"),
            }
        }
        while let Some(e) = rak.event() {
            match e {
                raknet::Event::Message(id, m) => rak.send(id, &m),
                e => println!("{e:?}"),
            }
        }
        net.work(now);
        rak.work(now);
        net.notes.drain(..).for_each(|n| println!("{n}"));
        for (to, d) in net.take_packets().into_iter().chain(rak.take_packets()) {
            if !lost() {
                let _ = udp.send_to(&d, to);
            }
        }
    }
}
