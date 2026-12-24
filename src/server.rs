//! Everything the plugin does, without the plugin: UDP and TCP come in with the time, and what to do about it goes out as a
//! list. So tests can run all of it without a server.
use crate::auth::{Identity, Secret, ServiceKeys};
use crate::data::Bedrock;
use crate::game::Skins;
use crate::host::{Ms, random};
use crate::java::Java;
use crate::nethernet::{self, NetherNet, Tcp};
use crate::raknet::{self, RakNet};
use crate::session::{Session, Step};
use crate::{names, versions};
use serde_json::json;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Settings {
    pub port: u16,
    /// Only let in players whose Xbox account Microsoft confirms. Always on if the server checks Java accounts, too.
    pub verify: bool,
    pub prefix: String,
    /// Name and second line in the server list.
    pub name: String,
    pub world: String,
    /// Other addresses at which clients can reach the UDP port.
    pub addresses: Vec<String>,
    pub view_distance: u8,
    pub debug: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            port: 19132,
            verify: true,
            prefix: names::DEFAULT_PREFIX.into(),
            name: "Gourd".into(),
            world: "Gourd".into(),
            addresses: vec![],
            view_distance: 10,
            debug: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Link {
    RakNet(SocketAddr),
    NetherNet(u32),
}
/// Someone who may join the game.
#[derive(Clone, Debug, PartialEq)]
pub struct Join {
    pub name: String,
    pub uuid: u128,
    pub address: SocketAddr,
    pub language: String,
    pub view_distance: u8,
}
/// What has to be done outside.
#[derive(Debug, PartialEq)]
pub enum Do {
    Udp(SocketAddr, Vec<u8>),
    Tcp(u32, Tcp),
    Join(u32, Join),
    /// A packet as a Java client would send it: number and content.
    Java(u32, i32, Vec<u8>),
    Leave(u32),
    Log(String),
    /// Only with the debug setting on.
    Debug(String),
}

pub struct Server {
    pub settings: Settings,
    raknet: RakNet,
    nethernet: NetherNet,
    pub keys: Option<ServiceKeys>,
    java: Rc<Java>,
    sessions: HashMap<u32, Session>,
    links: HashMap<Link, u32>,
    /// What differs between the versions, for each version that somebody has used.
    data: HashMap<u32, Rc<Bedrock>>,
    skins: Skins,
    next: u32,
    now: Ms,
    /// Seconds since 1970 when `now` was 0.
    epoch: u64,
    players: (u32, u32),
    status: String,
    out: Vec<Do>,
}
impl Server {
    /// `time` are the seconds since 1970, `now` the time that all other functions count from.
    pub fn new(settings: Settings, secret: Secret, java: Rc<Java>, now: Ms, time: u64) -> Self {
        let mut s = Self {
            settings,
            raknet: RakNet::new(),
            nethernet: NetherNet::new(secret),
            keys: None,
            java,
            sessions: HashMap::new(),
            links: HashMap::new(),
            data: HashMap::new(),
            skins: Skins::default(),
            next: 1,
            now,
            epoch: 0,
            players: (0, 0),
            status: String::new(),
            out: vec![],
        };
        s.set_time(now, time);
        s.set_players(0, 20);
        s
    }
    pub fn set_time(&mut self, now: Ms, time: u64) {
        self.epoch = time.saturating_sub(now / 1000);
    }
    fn time(&self) -> u64 {
        self.epoch + self.now / 1000
    }
    /// How many players are online, and how many fit.
    pub fn set_players(&mut self, online: u32, max: u32) {
        self.players = (online, max);
        let s = &self.settings;
        let plain = |t: &str| t.replace([';', '\n', '\\'], " ");
        let (protocol, version) = versions::NEWEST_RAKNET;
        self.raknet.status = format!(
            "MCPE;{};{protocol};{version};{online};{max};{};{};Survival;1;{p};{p};",
            plain(&s.name),
            self.raknet.guid(),
            plain(&s.world),
            p = s.port
        );
        let (protocol, version) = versions::NEWEST;
        self.status = json!({
            "dataVersion": 7, "name": s.name, "protocol": protocol, "version": version, "level": s.world, "players": online,
            "maxPlayers": max, "gameType": 0, "editor": false, "hardcore": false, "onlineAuth": true, "selfSignedAuth": !s.verify,
            "nonce": random::<8>().iter().map(|b| format!("{b:02x}")).collect::<String>(), "transportLayer": 2, "connection": 4,
        })
        .to_string();
    }
    pub fn count(&self) -> usize {
        self.sessions.len()
    }
    /// What has to be done since the last call.
    pub fn take(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }
    fn debug(&mut self, text: impl FnOnce() -> String) {
        if self.settings.debug {
            self.out.push(Do::Debug(text()));
        }
    }

    // ---- what comes in ----

    pub fn udp(&mut self, now: Ms, from: SocketAddr, data: &[u8]) {
        self.now = now;
        let r = match nethernet::is_stun(data) || nethernet::is_dtls(data) {
            true => self.nethernet.receive(now, from, data),
            false => self.raknet.receive(now, from, data),
        };
        if let Err(why) = r {
            self.debug(|| format!("{from}: ignored a UDP packet of {} bytes (first {:02x?}): {why}", data.len(), &data[..data.len().min(4)]));
        }
        self.pump();
    }
    pub fn tcp_open(&mut self, now: Ms, id: u32, from: SocketAddr, local: Option<IpAddr>) {
        self.now = now;
        if !self.nethernet.tcp_open(now, id, from, local) {
            self.debug(|| format!("{from}: too many TCP connections"));
            self.out.push(Do::Tcp(id, Tcp::Close));
        }
    }
    pub fn tcp_data(&mut self, now: Ms, id: u32, data: &[u8]) {
        self.now = now;
        let rules = nethernet::Rules {
            keys: self.keys.as_ref(),
            verify: self.settings.verify,
            time: self.time(),
            status: &self.status,
            port: self.settings.port,
            addresses: &self.settings.addresses,
            name: &self.settings.name,
        };
        let answers = self.nethernet.tcp_data(now, id, data, &rules);
        self.out.extend(answers.into_iter().map(|a| Do::Tcp(id, a)));
        self.pump();
    }
    pub fn tcp_closed(&mut self, id: u32) {
        self.nethernet.tcp_closed(id);
    }
    /// A packet the server sent to a player, as a Java client would get it.
    pub fn java(&mut self, now: Ms, session: u32, id: i32, data: &[u8]) {
        self.now = now;
        if let Some(s) = self.sessions.get_mut(&session) {
            s.java(now, id, data);
        }
    }
    /// The server ended a player's connection.
    pub fn java_closed(&mut self, now: Ms, session: u32) {
        self.now = now;
        if let Some(s) = self.sessions.get_mut(&session) {
            s.game_over("The server closed the connection");
        }
        self.pump();
    }
    /// Letting someone join didn't work.
    pub fn join_failed(&mut self, session: u32, why: &str) {
        if let Some(s) = self.sessions.get_mut(&session) {
            s.game_over(why);
        }
        self.pump();
    }
    /// Has to be called about every 10 ms, and after packets.
    pub fn work(&mut self, now: Ms) {
        self.now = now;
        for s in self.sessions.values_mut() {
            s.work(now);
        }
        for id in self.nethernet.idle_tcp(now) {
            self.out.push(Do::Tcp(id, Tcp::Close));
        }
        self.pump();
    }

    // ---- what goes out ----

    fn open(&mut self, link: Link, address: SocketAddr, offer: Option<Identity>) {
        let id = self.next;
        self.next += 1;
        let how = if offer.is_some() { "NetherNet" } else { "RakNet" };
        self.debug(|| format!("{address}: connected over {how}, now player connection {id}"));
        self.links.insert(link, id);
        self.sessions.insert(id, Session::new(id, (link, address), offer, self.java.clone(), self.settings.clone(), self.skins.clone(), self.now));
    }
    fn message(&mut self, link: Link, data: &[u8]) {
        let time = self.time();
        if let Some(s) = self.links.get(&link).and_then(|id| self.sessions.get_mut(id)) {
            s.receive(self.now, data, self.keys.as_ref(), time);
        }
    }
    fn closed(&mut self, link: Link, why: &str) {
        let Some(id) = self.links.remove(&link) else { return };
        let Some(mut s) = self.sessions.remove(&id) else { return };
        s.lost(why);
        self.actions(&mut s);
    }
    fn actions(&mut self, s: &mut Session) {
        let debug = self.settings.debug;
        self.out.extend(s.actions.drain(..).filter(|a| debug || !matches!(a, Do::Debug(_))));
    }
    /// Lets the connections and the players' sessions react to each other until there is nothing left to do.
    fn pump(&mut self) {
        while let Some(e) = self.raknet.event() {
            match e {
                raknet::Event::Opened(a) => self.open(Link::RakNet(a), a, None),
                raknet::Event::Message(a, m) => self.message(Link::RakNet(a), &m),
                raknet::Event::Closed(a, why) => self.closed(Link::RakNet(a), why),
            }
        }
        while let Some(e) = self.nethernet.event() {
            match e {
                nethernet::Event::Opened(n, a, who) => self.open(Link::NetherNet(n), a, Some(who)),
                nethernet::Event::Message(n, m) => self.message(Link::NetherNet(n), &m),
                nethernet::Event::Closed(n, why) => self.closed(Link::NetherNet(n), &why),
            }
        }
        self.admit();
        let mut ids: Vec<u32> = self.sessions.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let Some(mut s) = self.sessions.remove(&id) else { continue };
            for m in s.take_messages() {
                match s.link {
                    Link::RakNet(a) => self.raknet.send(a, &m),
                    Link::NetherNet(n) => self.nethernet.send(n, &m),
                }
            }
            self.actions(&mut s);
            if s.is_over(self.now) {
                match s.link {
                    Link::RakNet(a) => self.raknet.close(a, "goodbye"),
                    Link::NetherNet(n) => self.nethernet.close(n, "goodbye"),
                }
            }
            self.sessions.insert(id, s);
        }
        self.raknet.work(self.now);
        self.nethernet.work(self.now);
        let notes = std::mem::take(&mut self.nethernet.notes);
        for n in notes {
            self.debug(|| n);
        }
        let packets = self.raknet.take_packets().into_iter().chain(self.nethernet.take_packets());
        self.out.extend(packets.map(|(to, d)| Do::Udp(to, d)));
    }
    /// Gives a name to those who finished the login, and lets them join.
    fn admit(&mut self) {
        let ready: Vec<u32> = self.sessions.values().filter(|s| s.step == Step::Ready).map(|s| s.id).collect();
        for id in ready {
            let Some(who) = self.sessions.get(&id).and_then(|s| s.identity.clone()) else { continue };
            let uuid = names::uuid(&who);
            // the same account again: like on Java, the new connection wins
            for (_, old) in self.sessions.iter_mut().filter(|(i, s)| **i != id && s.uuid == Some(uuid)) {
                old.game_over("You logged in from another location");
                old.uuid = None;
            }
            let taken = |n: &str| self.sessions.values().any(|s| s.id != id && s.name.eq_ignore_ascii_case(n));
            let name = names::name(&self.settings.prefix, &who.name, uuid, taken);
            if let Some(s) = self.sessions.get_mut(&id) {
                let data = self.data.entry(s.protocol).or_insert_with(|| Rc::new(Bedrock::new(s.protocol, &self.java))).clone();
                s.join(name, uuid, data);
            }
        }
    }
}
