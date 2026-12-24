//! Joins any server with an account that Microsoft doesn't know, looks around, says hello and leaves. The server needs
//! `require_xbox_login = false`: `cargo run --example visit 127.0.0.1:19132 2259`
use bedrock_client::account::{Account, Service};
use server_tests::Phone;

fn main() {
    let mut args = std::env::args().skip(1);
    let server = args.next().expect("the address of the server").parse().expect("an address with a port");
    let protocol = args.next().map_or(2259, |p| p.parse().expect("the number of a protocol"));
    let mut p = match Phone::try_connect(server, Account::real(&Service::new("nobody"), "Visitor", 2_535_400_000_000_001), protocol) {
        Ok(p) => p,
        Err(code) => return println!("refused, HTTP {code}"),
    };
    p.enter();
    p.chat("hello from the test client");
    let ticks = args.next().map_or(40, |t| t.parse().expect("how many ticks it stays"));
    p.ticks(ticks);
    println!("at {:?}, {} chunks, players {:?}", p.world.feet(), p.world.chunks.len(), p.world.players.values().map(|p| &p.0).collect::<Vec<_>>());
    println!("texts {:?}", p.world.texts);
}
