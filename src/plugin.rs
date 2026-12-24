//! The connection to Gourd: settings, permissions, sockets and players.
use crate::auth::{self, Secret, ServiceKeys};
use crate::java::Java;
use crate::nethernet::Tcp;
use crate::server::{Do, Server, Settings};
use crate::{names, nethernet, versions};
use gourd_plugin::*;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

config! {
    struct Config {
        /// Write every step of every connection into the log. Turn it on if someone can't join, and send the log along.
        debug: bool = false,
        /// Bedrock players connect to this port, over UDP and TCP. 19132 is what the game suggests.
        port: u16 = 19132,
        /// Name and second line in the server list. The game cuts long texts off.
        name: String = "Gourd",
        second_line: String = "Java and Bedrock together",
        /// How many players fit, as the server list says it.
        max_players: u32 = 20,
        /// Every Bedrock player's name starts with this, so that it can't be the name of a Java player. It needs a character
        /// that Java names can't have, such as . * + or -
        prefix: String = ".",
        /// Only let in players whose Xbox account Microsoft confirms. If this is false, everyone can use every Bedrock name,
        /// also the name of someone you made an operator. It is always true if online_mode in gourd.toml is true.
        require_xbox_login: bool = true,
        /// The address (like "203.0.113.7") at which players outside of your home reach the server, if it isn't the address
        /// of this computer. Usually not needed, because players say at which address they came in.
        public_address: String = "",
        /// How many chunks Bedrock players can see at most. gourd.toml has a limit, too.
        view_distance: u8 = 10,
        /// Where to ask for the keys that prove Xbox logins. Whoever controls this address can log in as anyone.
        discovery_url: String = "https://client.discovery.minecraft-services.net/api/v1.0/discovery/MinecraftPE/builds/1.0.0.0",
    }
}
#[data]
struct Start {
    /// Checked by the main part; everything else is read from the settings again.
    prefix: String,
    verify: bool,
    players: u32,
}
#[data]
enum Tell {
    Players(u32),
}
const KEY_FILE: &str = "server.key";
/// Microsoft changes its keys now and then, and announces the next one some time before.
const NEW_KEYS: Duration = Duration::from_secs(600);
const RETRY: Duration = Duration::from_secs(20);

fn host_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split('/').next()?;
    Some(if host.contains(':') { host.to_owned() } else { format!("{host}:{}", if scheme == "http" { 80 } else { 443 }) })
}

#[plugin(name = "Geyser")]
fn main(server: &mut Setup) -> Result {
    let config = Config::load();
    let mut prefix = config.prefix.clone();
    if !names::good_prefix(&config.prefix) {
        warn!(
            "\"{}\" can't be the prefix of Bedrock names, because Java players could have such names. Using \"{}\"",
            config.prefix,
            names::DEFAULT_PREFIX
        );
        prefix = names::DEFAULT_PREFIX.into();
    }
    if !nethernet::a_moment_is_right() {
        return Err("this plugin was built with a Rust version that it doesn't work with. Take the finished file from its website".into());
    }
    let verify = config.require_xbox_login || online_mode();
    let mut permits = vec![Permit::ListenUdp(config.port), Permit::ListenTcp(config.port), Permit::VirtualPlayers];
    if verify {
        let discovery = host_of(&config.discovery_url).ok_or("discovery_url in config.toml isn't an address")?;
        if discovery == auth::DISCOVERY_HOST {
            permits.push(Permit::Connect(auth::AUTH_HOST.into()));
        } else {
            warn!("discovery_url is changed: {discovery} decides which Xbox logins are real");
        }
        permits.push(Permit::Connect(discovery));
    } else {
        warn!("Xbox logins aren't checked (require_xbox_login = false): anyone can join with any Bedrock name");
    }
    if !server.needs(permits) {
        return Ok(());
    }
    let worker = start_worker(run, Start { prefix, verify, players: 0 })?;
    let shown = shared(u32::MAX);
    server.every(ticks(20), move || {
        let n = players().len() as u32;
        if shown.get() == n {
            return Ok(());
        }
        shown.set(n);
        worker.send(&Tell::Players(n))
    });
    Ok(())
}

/// Who is connected, by the number of the session.
#[derive(Default)]
struct Outside {
    tcp: HashMap<u32, TcpConnection>,
    players: HashMap<u32, PlayerConnection>,
    next: u32,
}
#[derive(Clone, Copy)]
struct Part {
    worker: Worker,
    server: Shared<Server>,
    outside: Shared<Outside>,
    udp: Shared<UdpSocket>,
}
fn now() -> u64 {
    clock().as_millis() as u64
}

fn run(worker: Worker, start: Start) -> Result {
    let c = Config::load();
    let secret = match read_bytes(KEY_FILE).ok().and_then(|b| Secret::from_bytes(&b)) {
        Some(s) => s,
        None => {
            let s = Secret::new();
            write_file(KEY_FILE, s.to_bytes())?;
            s
        }
    };
    let settings = Settings {
        port: c.port,
        verify: start.verify,
        prefix: start.prefix,
        name: c.name.clone(),
        world: c.second_line.clone(),
        addresses: Some(c.public_address.trim().to_owned()).filter(|a| !a.is_empty()).into_iter().collect(),
        view_distance: c.view_distance.clamp(2, 32),
        debug: c.debug,
    };
    let java = Rc::new(Java::new(&registry, block_states(), english_texts()));
    let mut core = Server::new(settings, secret, java, now(), unix_time());
    core.set_players(start.players, c.max_players);
    let udp = worker.listen_udp(c.port)?;
    let tcp = worker.listen_tcp(c.port)?;
    let part = Part { worker, server: shared(core), outside: shared(Outside::default()), udp: shared(udp) };

    udp.on_packet(move |from, data| {
        part.server.edit(|s| s.udp(now(), from, data));
        part.act();
    });
    tcp.on_connect(move |connection| {
        let id = part.outside.edit(|o| {
            o.next = o.next.wrapping_add(1);
            o.tcp.insert(o.next, connection);
            o.next
        });
        connection.on_data(move |data| {
            part.server.edit(|s| s.tcp_data(now(), id, data));
            part.act();
        });
        connection.on_close(move |_| {
            part.outside.edit(|o| o.tcp.remove(&id));
            part.server.edit(|s| s.tcp_closed(id));
        });
        let local = connection.local_address().ok().map(|a| a.ip());
        let from = connection.address()?;
        part.server.edit(|s| s.tcp_open(now(), id, from, local));
        part.act();
        Ok(())
    });
    worker.every(Duration::from_millis(10), move || {
        part.server.edit(|s| s.work(now()));
        part.act();
    });
    worker.every(Duration::from_secs(60), move || part.server.edit(|s| s.set_time(now(), unix_time())));
    let max = c.max_players;
    worker.on_message(move |Tell::Players(n)| part.server.edit(|s| s.set_players(n, max)));
    if start.verify {
        load_keys(part, c.discovery_url.clone());
    }
    log!("Bedrock players can join on port {} (UDP and TCP). Supported: {} to {}", c.port, "26.40", versions::NEWEST.1);
    Ok(())
}

/// Asks Microsoft for its keys, and does it again later.
fn load_keys(part: Part, discovery: String) {
    let failed = shared(false);
    let done = move |r: Result<ServiceKeys>, discovery: String| {
        let wait = match r {
            Ok(keys) => {
                let first = part.server.edit(|s| s.keys.replace(keys).is_none());
                if first || failed.get() {
                    log!("Xbox logins can be checked");
                }
                failed.set(false);
                NEW_KEYS
            }
            Err(e) => {
                if !failed.get() {
                    let still = part.server.edit(|s| s.keys.is_some());
                    let effect = if still { "Using the ones from before" } else { "Until that works, no Bedrock player can join" };
                    warn!("can't get the keys for Xbox logins from Microsoft: {e:?}. {effect}. Trying again every {} s", RETRY.as_secs());
                }
                failed.set(true);
                RETRY
            }
        };
        part.worker.after(wait, move || load_keys(part, discovery));
    };
    let again = discovery.clone();
    let ask = fetch(&discovery).send(move |a| match found(a, auth::service_address) {
        Err(e) => done(Err(e), discovery),
        Ok(service) => {
            let d = discovery.clone();
            let r = fetch(&format!("{service}/.well-known/openid-configuration")).send(move |a| match found(a, auth::key_address) {
                Err(e) => done(Err(e), d),
                Ok((address, issuer)) => {
                    let d2 = d.clone();
                    let r = fetch(&address).send(move |a| done(found(a, |t| ServiceKeys::read(&issuer, t)), d2));
                    if let Err(e) = r {
                        done(Err(e), d);
                    }
                }
            });
            if let Err(e) = r {
                done(Err(e), discovery);
            }
        }
    });
    if let Err(e) = ask {
        done(Err(e), again);
    }
}
fn found<T>(answer: Result<Response>, read: impl FnOnce(&str) -> Option<T>) -> Result<T> {
    let a = answer?;
    if !a.is_ok() {
        return Err(format!("the answer was number {}", a.status).into());
    }
    read(&a.text()).ok_or_else(|| "the answer wasn't understood".into())
}

impl Part {
    /// Does what the core wants to have done. Doing it can lead to more.
    fn act(self) {
        for _ in 0..8 {
            let list = self.server.edit(|s| s.take());
            if list.is_empty() {
                return;
            }
            for d in list {
                self.one(d);
            }
        }
    }
    fn one(self, d: Do) {
        match d {
            // a packet that can't be sent is like one that got lost
            Do::Udp(to, data) => drop(self.udp.edit(|u| u.send(to, &data))),
            Do::Tcp(id, what) => {
                let Some(c) = self.outside.edit(|o| o.tcp.get(&id).copied()) else { return };
                match what {
                    Tcp::Send(data) => drop(c.send(&data)),
                    Tcp::Close => c.close(),
                }
            }
            Do::Join(id, j) => {
                let mut who = VirtualPlayer::new(&j.name, j.uuid, j.address);
                if !j.language.is_empty() {
                    who.language = j.language;
                }
                who.view_distance = j.view_distance;
                match self.worker.join_player(who) {
                    Ok(c) => {
                        self.outside.edit(|o| o.players.insert(id, c));
                        c.on_packet(move |p| {
                            self.server.edit(|s| s.java(now(), id, p.id, p.data));
                        });
                        c.on_close(move || {
                            self.outside.edit(|o| o.players.remove(&id));
                            self.server.edit(|s| s.java_closed(now(), id));
                            self.act();
                        });
                    }
                    Err(e) => {
                        warn!("{} can't join: {e:?}", j.name);
                        self.server.edit(|s| s.join_failed(id, &format!("{e:?}")));
                    }
                }
            }
            Do::Java(id, packet, data) => {
                if let Some(c) = self.outside.edit(|o| o.players.get(&id).copied()) {
                    drop(c.send(packet, &data));
                }
            }
            Do::Leave(id) => {
                if let Some(c) = self.outside.edit(|o| o.players.remove(&id)) {
                    c.leave();
                }
            }
            Do::Log(text) => log!("{text}"),
            Do::Debug(text) => log!("(debug) {text}"),
        }
    }
}
