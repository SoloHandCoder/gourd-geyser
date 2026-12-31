//! One Bedrock player, from the first packet to the last.
pub mod login;

use crate::auth::{Identity, ServiceKeys};
use crate::data::Bedrock;
use crate::game::{Game, Skins};
use crate::host::Ms;
use crate::ids;
use crate::io::Writer;
use crate::java::{Java, JavaWriter};
use crate::server::{Do, Join, Link, Settings};
use crate::wire::{Packet, Wire};
use login::Client;
use std::net::SocketAddr;
use std::rc::Rc;

/// How far they are. Every step only takes the packets that belong to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Settings,
    Login,
    /// The packet that proves that the client has its key. Until then, it could be a stolen login.
    Handshake,
    Packs,
    /// Waits for [`Session::join`].
    Ready,
    Playing,
    /// The client was told goodbye.
    Over(Ms),
}
/// Packets are written into the log one by one until there were this many.
const LOGGED: u32 = 400;
const LOGIN_TIME: Ms = 60_000;
/// Clients leave by themselves when they are told to. After this time they are thrown out.
const GOODBYE: Ms = 3000;

pub struct Session {
    pub id: u32,
    pub link: Link,
    pub address: SocketAddr,
    pub step: Step,
    /// Who the NetherNet offer said it is.
    offer: Option<Identity>,
    pub identity: Option<Identity>,
    pub client: Client,
    pub name: String,
    pub uuid: Option<u128>,
    pub protocol: u32,
    pub java: Rc<Java>,
    pub settings: Settings,
    pub actions: Vec<Do>,
    pub now: Ms,
    wire: Wire,
    started: Ms,
    joined: bool,
    out: Vec<Packet>,
    messages: Vec<Vec<u8>>,
    logged: u32,
    game: Option<Box<Game>>,
    pub skins: Skins,
}
impl Session {
    pub fn new(
        id: u32,
        (link, address): (Link, SocketAddr),
        offer: Option<Identity>,
        java: Rc<Java>,
        settings: Settings,
        skins: Skins,
        now: Ms,
    ) -> Self {
        Self {
            id,
            link,
            address,
            step: Step::Settings,
            offer,
            identity: None,
            client: Client::default(),
            name: String::new(),
            uuid: None,
            protocol: 0,
            java,
            settings,
            actions: vec![],
            now,
            wire: Wire::default(),
            started: now,
            joined: false,
            out: vec![],
            messages: vec![],
            logged: 0,
            game: None,
            skins,
        }
    }
    pub fn debug(&mut self, text: impl FnOnce() -> String) {
        if self.settings.debug {
            let who = if self.name.is_empty() { self.address.to_string() } else { self.name.clone() };
            self.actions.push(Do::Debug(format!("[{}] {who}: {}", self.id, text())));
        }
    }
    pub fn log(&mut self, text: String) {
        self.actions.push(Do::Log(text));
    }

    /// Sends a packet to the client together with others.
    pub fn send(&mut self, id: u16, content: &Writer) {
        if self.logged < LOGGED && !matches!(self.step, Step::Over(_)) {
            self.logged += 1;
            self.debug(|| format!("-> {} ({} bytes)", ids::name(id), content.0.len()));
        }
        self.out.push((id, content.0.clone()));
    }
    /// Sends everything that is waiting. Must happen before the way of sending changes.
    pub fn flush(&mut self) {
        // smaller batches, so that one message never gets too large
        let mut rest = std::mem::take(&mut self.out);
        while !rest.is_empty() {
            let mut size = 0;
            let fits = |p: &&Packet| {
                size += p.1.len();
                size <= p.1.len() || size < 1 << 20
            };
            let n = rest.iter().take(500).take_while(fits).count();
            let next = rest.split_off(n);
            let message = self.wire.write(&rest);
            self.messages.push(message);
            rest = next;
        }
    }
    pub fn take_messages(&mut self) -> Vec<Vec<u8>> {
        self.flush();
        std::mem::take(&mut self.messages)
    }

    /// Something came from the client.
    pub fn receive(&mut self, now: Ms, data: &[u8], keys: Option<&ServiceKeys>, time: u64) {
        self.now = now;
        if matches!(self.step, Step::Over(_)) {
            return;
        }
        let packets = match self.wire.read(now, data) {
            Ok(p) => p,
            Err(why) => {
                self.debug(|| format!("a message of {} bytes (first {:02x?}) can't be read: {why}", data.len(), &data[..data.len().min(16)]));
                return self.kick("The server couldn't read what your game sent.", why);
            }
        };
        for (id, content) in packets {
            let before = self.step;
            if self.logged < LOGGED {
                self.logged += 1;
                self.debug(|| format!("<- {} ({} bytes)", ids::name(id), content.len()));
            }
            if let Err(why) = self.packet(id, &content, keys, time) {
                let start = &content[..content.len().min(64)];
                self.debug(|| format!("{} (number {id}, {} bytes, first {start:02x?}) can't be read: {why}", ids::name(id), content.len()));
                if before != Step::Playing {
                    return self.kick("The server couldn't read what your game sent.", why);
                }
            }
            // What came in the same message as the login wasn't encrypted, so it proves nothing.
            if matches!(self.step, Step::Over(_)) || before == Step::Login {
                return;
            }
        }
    }
    pub fn work(&mut self, now: Ms) {
        self.now = now;
        if !matches!(self.step, Step::Playing | Step::Over(_)) && now > self.started + LOGIN_TIME {
            self.kick("Joining took too long.", "the login took longer than a minute");
        }
        if let Some(mut g) = self.game.take() {
            g.work(self);
            self.game = Some(g);
        }
    }

    /// Tells the client why it has to go. `why` is for the log.
    pub fn kick(&mut self, text: &str, why: &str) {
        if matches!(self.step, Step::Over(_)) {
            return;
        }
        let who = if self.name.is_empty() { self.address.to_string() } else { format!("{} ({})", self.name, self.address) };
        self.log(format!("{who} couldn't stay: {why}"));
        self.game_over(text);
    }
    pub fn game_over(&mut self, text: &str) {
        if matches!(self.step, Step::Over(_)) {
            return;
        }
        // the reason (41, "disconnected") only matters if there is no text
        let mut w = Writer::new();
        w.var(41).uvar(0).str(text).str("");
        self.send(ids::Disconnect, &w);
        self.debug(|| format!("sent goodbye: {text:?}"));
        self.step = Step::Over(self.now + GOODBYE);
        self.leave();
    }
    fn leave(&mut self) {
        self.game = None;
        if std::mem::take(&mut self.joined) {
            self.skins.borrow_mut().remove(&self.uuid.unwrap_or(0));
            self.actions.push(Do::Leave(self.id));
        }
    }
    /// The connection is gone.
    pub fn lost(&mut self, why: &str) {
        self.debug(|| format!("the connection ended: {why}"));
        if self.step == Step::Playing {
            self.log(format!("{} left ({why})", self.name));
        }
        self.leave();
    }
    pub fn is_over(&self, now: Ms) -> bool {
        matches!(self.step, Step::Over(t) if now > t)
    }

    /// The login is done; the player gets this name and enters the game.
    pub fn join(&mut self, name: String, uuid: u128, data: Rc<Bedrock>) {
        let (c, how) = (&self.client, if self.offer.is_some() { "NetherNet" } else { "RakNet" });
        self.actions.push(Do::Log(format!("{name} joins with Bedrock {} on {} over {how}", c.version, c.device)));
        self.name = name;
        self.uuid = Some(uuid);
        self.step = Step::Playing;
        self.joined = true;
        self.game = Some(Box::new(Game::new(data)));
        if let Some(skin) = self.client.skin.take() {
            self.skins.borrow_mut().insert(uuid, skin);
        }
        let join = Join {
            name: self.name.clone(),
            uuid,
            address: self.address,
            language: self.client.language.to_lowercase(),
            view_distance: self.settings.view_distance,
        };
        self.actions.push(Do::Join(self.id, join));
    }
    /// A packet from the Java side of the server.
    pub fn java(&mut self, now: Ms, id: i32, data: &[u8]) {
        self.now = now;
        let Some(mut g) = self.game.take() else { return };
        let java = self.java.clone();
        let name = Java::name(&java.s2c, id);
        if let Err(why) = g.java(self, name, data) {
            let start = &data[..data.len().min(64)];
            self.debug(|| format!("the server's packet {name} ({} bytes, first {start:02x?}) can't be read: {why}", data.len()));
        }
        self.game = Some(g);
    }
    fn play(&mut self, id: u16, content: &[u8]) -> Result<(), crate::io::Bad> {
        let Some(mut g) = self.game.take() else { return Ok(()) };
        let r = g.bedrock(self, id, content);
        self.game = Some(g);
        r
    }
    /// Sends a packet to the server like a Java client.
    pub fn to_java(&mut self, name: &str, content: JavaWriter) {
        let id = self.java.c2s(name);
        if id >= 0 {
            self.actions.push(Do::Java(self.id, id, content.0));
        }
    }
}
