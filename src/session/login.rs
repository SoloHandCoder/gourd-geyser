//! From the first packet to the point where the player may enter: version, compression, account, encryption, resource packs.
use super::{Session, Step};
use crate::auth::{self, ServiceKeys};
use crate::io::{Bad, Reader, Writer};
use crate::{ids, versions};
use crate::game::Skin;
use serde_json::Value;
use std::rc::Rc;

/// What the client says about itself. Nobody checks any of it.
#[derive(Clone, Debug, Default)]
pub struct Client {
    pub version: String,
    pub language: String,
    pub device: String,
    /// 1 mouse, 2 touch, 3 controller, 4 motion controller
    pub input: i64,
    pub skin: Option<Rc<Skin>>,
}
impl Client {
    /// Compares versions like "26.44" or "1.26.44".
    pub fn is_at_least(&self, major: u32, minor: u32) -> bool {
        let mut n = self.version.split('.').map(|p| p.parse::<u32>().unwrap_or(0)).skip_while(|n| *n == 1);
        (n.next().unwrap_or(0), n.next().unwrap_or(0)) >= (major, minor)
    }
    fn read(v: &Value) -> Self {
        let text = |key: &str| -> String { v[key].as_str().unwrap_or("?").chars().filter(|c| !c.is_control()).take(40).collect() };
        let systems = [
            "?",
            "Android",
            "iOS",
            "macOS",
            "Fire OS",
            "Gear VR",
            "HoloLens",
            "Windows",
            "Windows (old)",
            "a dedicated client",
            "tvOS",
            "PlayStation",
            "Switch",
            "Xbox",
            "Windows Phone",
            "Linux",
        ];
        let system = v["DeviceOS"].as_u64().and_then(|n| systems.get(n as usize)).unwrap_or(&"?");
        Self {
            version: text("GameVersion"),
            language: text("LanguageCode"),
            device: format!("{system} ({})", text("DeviceModel")),
            input: v["CurrentInputMode"].as_i64().unwrap_or_default(),
            skin: Skin::read(v).map(Rc::new),
        }
    }
}

impl Session {
    pub(super) fn packet(&mut self, id: u16, content: &[u8], keys: Option<&ServiceKeys>, time: u64) -> Result<(), Bad> {
        let mut r = Reader(content);
        match (self.step, id) {
            (Step::Settings, ids::RequestNetworkSettings) => {
                let protocol = r.i32_be()? as u32;
                self.debug(|| format!("it speaks protocol {protocol} ({})", versions::name(protocol).unwrap_or("not supported")));
                if let Some(text) = versions::refusal(protocol) {
                    // the game's own message for clients that don't show the text
                    self.send(ids::PlayStatus, Writer::new().i32_be(if protocol > versions::NEWEST.0 { 2 } else { 1 }));
                    self.kick(&text, &format!("it has an unsupported version (protocol {protocol})"));
                    return Ok(());
                }
                self.protocol = protocol;
                let mut w = Writer::new();
                // compress from 1 byte on, with zlib; no throttling
                w.u16(1).u16(0).bool(false).u8(0).f32(0.0);
                if protocol >= versions::V26_70 {
                    w.u8(0);
                }
                self.send(ids::NetworkSettings, &w);
                self.flush();
                self.wire.compress();
                self.step = Step::Login;
            }
            (Step::Login, ids::Login) => {
                let _protocol = r.i32_be()?;
                let mut r = Reader(r.blob()?);
                let mut part = || -> Result<String, Bad> {
                    let n = r.u32()? as usize;
                    String::from_utf8(r.take(n)?.to_vec()).map_err(|_| "a text in it isn't UTF-8")
                };
                let (login, client) = (part()?, part()?);
                self.login(&login, &client, keys, time);
            }
            (Step::Handshake, ids::ClientToServerHandshake) => {
                self.debug(|| "encryption works".into());
                self.logged_in();
            }
            (Step::Packs, ids::ResourcePackClientResponse) => {
                let status = r.uvar()?;
                self.debug(|| format!("about resource packs: {}", r.str().unwrap_or_default()));
                match status {
                    0 => self.kick("You have to accept the resource packs, even though there are none.", "it refused the resource packs"),
                    1 => {}
                    2 => {
                        let mut w = Writer::new();
                        // nothing forced, no packs, any version, no experiments, none before
                        w.bool(false).uvar(0).str("*").u32(0).bool(false).u8(0);
                        self.send(ids::ResourcePackStack, &w);
                    }
                    3 => self.step = Step::Ready,
                    _ => return Err("an unknown answer"),
                }
            }
            (Step::Packs, ids::ClientCacheStatus) | (Step::Ready, _) => {}
            (Step::Playing, _) => return self.play(id, content),
            (Step::Over(_), _) => {}
            // harmless things that clients send whenever they like
            (Step::Packs, _) => self.debug(|| "ignored, too early".into()),
            _ => return Err("it doesn't belong here"),
        }
        Ok(())
    }
    fn login(&mut self, login: &str, client: &str, keys: Option<&ServiceKeys>, time: u64) {
        let (who, about) = match auth::check_login(login, client, keys, self.settings.verify, time) {
            Ok(r) => r,
            Err(why) if why == auth::NO_KEYS => {
                return self.kick("This server can't reach Microsoft right now to check your account. Try again in a minute.", &why);
            }
            Err(why) => return self.kick("Your Xbox account couldn't be checked. Sign in to Minecraft and try again.", &why),
        };
        if self.offer.as_ref().is_some_and(|o| o.key != who.key) {
            return self.kick("Your Xbox account couldn't be checked.", "its connection and its login belong to different keys");
        }
        self.client = Client::read(&about);
        let c = self.client.clone();
        let account = who.xuid.map_or("not confirmed by Microsoft".into(), |x| format!("Xbox number {x}"));
        self.debug(|| {
            format!("login of {:?} ({account}), version {}, language {}, {}, input {}", who.name, c.version, c.language, c.device, c.input)
        });
        self.identity = Some(who.clone());
        if self.offer.is_some() {
            // encrypted already, and the offer has proven who has the key
            return self.logged_in();
        }
        match self.encrypt(&who.key) {
            Ok(()) => self.step = Step::Handshake,
            Err(why) => self.kick("The server couldn't agree on encryption with your game.", &why),
        }
    }
    fn encrypt(&mut self, key: &auth::Key) -> Result<(), auth::Refused> {
        let text = self.wire.agree(key)?;
        self.send(ids::ServerToClientHandshake, Writer::new().str(&text));
        // that was the last packet without encryption
        self.flush();
        self.wire.start_encryption();
        Ok(())
    }
    fn logged_in(&mut self) {
        self.send(ids::PlayStatus, Writer::new().i32_be(0));
        let mut w = Writer::new();
        // forced, addons, scripts, no "vibrant visuals"; no world template; no packs
        w.bool(false).bool(false).bool(false).bool(false).uuid(0).str("").uvar(0);
        self.send(ids::ResourcePacksInfo, &w);
        self.step = Step::Packs;
    }
}
