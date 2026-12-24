//! Confirmed players who send nonsense while they play. The server and the plugin have to go on for everybody else.
use bedrock_client::bytes::Out;
use server_tests::*;
use std::time::{Duration, Instant};

struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n.max(1)
    }
    /// Changes a few bytes, or cuts, or repeats, or makes up all of it.
    fn spoil(&mut self, b: &mut Vec<u8>) {
        const EVIL: [u8; 8] = [0, 1, 0x7f, 0x80, 0xff, 0xfe, 0x40, 0x0f];
        match self.roll(8) {
            0 => b.truncate(self.roll(b.len())),
            1 => {
                let n = self.roll(60);
                *b = (0..n).map(|_| self.roll(256) as u8).collect();
            }
            2 => b.extend_from_within(..),
            3 if !b.is_empty() => {
                // a number that is as big as it gets
                let i = self.roll(b.len());
                b.splice(i..i + 1, [0xff, 0xff, 0xff, 0xff, 0x0f]);
            }
            _ => {
                for _ in 0..=self.roll(4) {
                    if !b.is_empty() {
                        let i = self.roll(b.len());
                        b[i] = if self.roll(2) == 0 { EVIL[self.roll(8)] } else { self.roll(256) as u8 };
                    }
                }
            }
        }
    }
}
/// Does a bit of everything, so that there are good packets to spoil.
fn examples(p: &mut Phone) {
    let [x, y, z] = p.floor();
    // what the one before left
    p.command("kill @e[type=!player]");
    p.command("fill ~-4 ~ ~-4 ~4 ~4 ~4 air");
    p.command("clear @s");
    p.sync();
    p.set_block([x + 2, y, z], "chest");
    p.give("dirt 10");
    let w = p.open([x + 2, y, z]);
    let dirt = p.world.slot(0, 0);
    p.ask(&[shift(0, 3, at(place::HOTBAR, 0, &dirt), at(place::WINDOW, 4, &Default::default()))]);
    p.close(w);
    p.ticks(3);
    p.blocks.push((0, [x + 2, y, z], 1));
    p.ticks(2);
    p.use_item(1, [0; 3], 255, [0.0; 3]);
    p.command("summon pig ~1 ~ ~ {NoAI:1b}");
    p.until("a pig", |p| !p.world.find("pig").is_empty());
    let pig = p.world.find("pig")[0].0;
    p.use_on(pig, 0);
    p.use_on(pig, 1);
    p.chat("hello");
    p.sync();
}

#[test]
fn nonsense_while_playing() {
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    let mut slowest = Duration::ZERO;
    let mut thrown_out = 0;
    for v in VERSIONS {
        // a new server each time, because one address can only try to join a few times in a minute
        let h = host();
        let mut witness = Phone::join(&h, "Witness", 2193);
        for round in 0..6 {
            let mut p = Phone::join(&h, &format!("Bad{v}x{round}"), v);
            examples(&mut p);
            let good = p.client.sent.clone();
            for n in 0..800 {
                if p.client.bye.is_some() || p.client.is_closed() {
                    thrown_out += 1;
                    break;
                }
                let (id, mut body) = good[dice.roll(good.len())].clone();
                let id = if dice.roll(6) == 0 { dice.roll(360) as u32 } else { id };
                // /kick and /stop would be a success for the wrong reason
                if id == 77 {
                    continue;
                }
                dice.spoil(&mut body);
                p.client.send(id, Out(body));
                if n % 10 == 0 {
                    p.step();
                }
                if n % 50 == 0 {
                    let start = Instant::now();
                    witness.sync();
                    slowest = slowest.max(start.elapsed());
                }
            }
            let start = Instant::now();
            witness.sync();
            slowest = slowest.max(start.elapsed());
        }
        witness.leave();
        // and the next one can play as if nothing had happened
        let mut p = Phone::join(&h, "Good", v);
        examples(&mut p);
        p.leave();
    }
    println!("{thrown_out} of 30 were thrown out, and the longest wait for the others was {slowest:?}");
    assert!(slowest < Duration::from_secs(3), "{slowest:?}");
}
