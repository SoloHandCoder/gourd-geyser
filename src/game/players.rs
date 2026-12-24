//! The list of players, and what they look like.
use super::Game;
use crate::auth::from_base64;
use crate::ids;
use crate::io::{Bad, Writer};
use crate::java::JavaReader;
use crate::session::Session;
use crate::versions;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// What a player looks like. The picture is in RGBA.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skin {
    id: String,
    patch: String,
    image: (u32, u32, Vec<u8>),
    cape: (u32, u32, Vec<u8>),
    cape_id: String,
    geometry: String,
    engine: String,
    slim: bool,
    persona: bool,
    cape_on_classic: bool,
}
/// The skins of all Bedrock players, so they can see each other's.
pub type Skins = Rc<RefCell<HashMap<u128, Rc<Skin>>>>;

const MAX_IMAGE: usize = 512 * 512 * 4;
const MAX_GEOMETRY: usize = 512 * 1024;
const PLAIN: &str = r#"{"geometry":{"default":"geometry.humanoid.custom"}}"#;

impl Skin {
    /// The one that a client says it has. Others get it, so everything that could trouble them is refused.
    pub fn read(v: &serde_json::Value) -> Option<Self> {
        let text = |k: &str| v[k].as_str().unwrap_or("");
        let bytes = |k: &str| from_base64(text(k)).unwrap_or_default();
        let json = |k: &str, max: usize| {
            let t = String::from_utf8(bytes(k)).ok().filter(|t| t.len() <= max)?;
            if t.trim().is_empty() || t.trim() == "null" { Some(String::new()) } else { serde_json::from_str::<serde::de::IgnoredAny>(&t).is_ok().then_some(t) }
        };
        let image = |k: &str| {
            let size = |side: &str| v[format!("{k}Image{side}")].as_u64().unwrap_or(0).min(4096) as u32;
            let (w, h, data) = (size("Width"), size("Height"), bytes(&format!("{k}Data")));
            ((w * h * 4) as usize == data.len() && data.len() <= MAX_IMAGE).then_some((w, h, data))
        };
        let skin = image("Skin").filter(|i| matches!((i.0, i.1), (64, 32) | (64, 64) | (128, 64) | (128, 128) | (256, 256) | (512, 512)))?;
        let patch = json("SkinResourcePatch", 4096).filter(|p| !p.is_empty())?;
        let short = |k: &str| text(k).chars().take(200).collect::<String>();
        Some(Self {
            id: short("SkinId"),
            patch,
            image: skin,
            cape: image("Cape").unwrap_or_default(),
            cape_id: short("CapeId"),
            geometry: json("SkinGeometryData", MAX_GEOMETRY)?,
            engine: short("SkinGeometryDataEngineVersion"),
            slim: text("ArmSize") == "slim",
            persona: v["PersonaSkin"].as_bool().unwrap_or(false),
            cape_on_classic: v["CapeOnClassicSkin"].as_bool().unwrap_or(false),
        })
    }
    /// For Java players: a simple figure whose colors depend on who it is.
    pub fn simple(who: u128) -> Self {
        let pick = |list: &[u32], n: u32| list[(who >> n) as usize % list.len()];
        let skin = pick(&[0xF2C9A0, 0xD9A066, 0xA9713C, 0x6B4423, 0xFFDDBB], 3);
        let hair = pick(&[0x2B1B0E, 0x5A3A1C, 0xC9A227, 0x9B3A1E, 0x1A1A1A, 0x8A8A8A], 11);
        let shirt = pick(&[0x3C8D40, 0x2F6DB5, 0xB53A2F, 0x8E44AD, 0xD68910, 0x16A085, 0x5D6D7E, 0xC2185B], 19);
        let legs = pick(&[0x2C3E70, 0x3B3B3B, 0x4E342E, 0x355E3B], 27);
        let mut image = vec![0u8; 64 * 64 * 4];
        let mut fill = |x: usize, y: usize, w: usize, h: usize, color: u32| {
            for (x, y) in (y..y + h).flat_map(|y| (x..x + w).map(move |x| (x, y))) {
                // a little uneven, so it doesn't look like plastic
                let shade = 100 - (x * 7 + y * 13) as u32 % 4 * 3;
                let c = [16, 8, 0].map(|s| ((color >> s & 255) * shade / 100) as u8);
                image[(y * 64 + x) * 4..][..4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        };
        // where the parts are is the same for every skin
        fill(0, 0, 32, 16, skin);
        fill(8, 0, 8, 8, hair);
        fill(0, 8, 32, 3, hair);
        fill(24, 8, 8, 6, hair);
        for x in [9, 13] {
            fill(x, 12, 2, 1, 0xFFFFFF);
        }
        for x in [10, 13] {
            fill(x, 12, 1, 1, 0x3A2A6B);
        }
        fill(11, 14, 2, 1, 0x8C5A4A);
        fill(16, 16, 24, 16, shirt);
        for (x, y) in [(0, 16), (16, 48)] {
            fill(x, y, 16, 16, legs);
            fill(x, y + 13, 16, 3, 0x303030);
        }
        for (x, y) in [(40, 16), (32, 48)] {
            fill(x, y, 16, 16, skin);
            fill(x, y + 4, 16, 5, shirt);
        }
        Self {
            id: format!("gourd-{who:032x}"),
            patch: PLAIN.into(),
            image: (64, 64, image),
            engine: "0.0.0".into(),
            ..Self::default()
        }
    }
    fn write(&self, w: &mut Writer, protocol: u32) {
        let picture = |w: &mut Writer, (x, y, data): &(u32, u32, Vec<u8>)| _ = w.u32(*x).u32(*y).blob(data);
        w.str(&self.id);
        if protocol < versions::V26_60 {
            w.str("");
        }
        w.str(&self.patch);
        picture(w, &self.image);
        w.uvar(0);
        picture(w, &self.cape);
        w.str(&self.geometry).str(&self.engine).str("").str(&self.cape_id).str(&format!("{}{}", self.id, self.cape_id));
        // color of the skin, no parts of a persona and no colors for them
        w.u8(!self.slim as u8).i32(0).uvar(0).uvar(0);
        w.bool(true).bool(self.persona).bool(self.cape_on_classic).bool(true).bool(true).str("true").str("");
    }
}

#[derive(Clone, Debug, Default)]
struct Listed {
    name: String,
    mode: i32,
    listed: bool,
    /// Another name for the list.
    shown: Option<String>,
}
#[derive(Default)]
pub struct Players {
    list: HashMap<u128, Listed>,
    /// The operator level.
    pub level: i32,
}

impl Game {
    pub fn player_list(&mut self, s: &mut Session, name: &str, r: &mut JavaReader) -> Result<(), Bad> {
        if name == "player_info_remove" {
            for _ in 0..r.count(16)? {
                let who = r.u128()?;
                if self.players.list.remove(&who).is_some() {
                    self.unlist(s, who);
                }
            }
            return Ok(());
        }
        let java = s.java.clone();
        let mask = r.u8()?;
        for _ in 0..r.count(16)? {
            let who = r.u128()?;
            let mut p = self.players.list.remove(&who).unwrap_or_default();
            let before = p.clone();
            if mask & 1 != 0 {
                p.name = r.str()?.into();
                for _ in 0..r.count(3)? {
                    (r.str()?, r.str()?);
                    r.opt(|r| r.str())?;
                }
            }
            if mask & 2 != 0 && r.bool()? {
                (r.u128()?, r.i64()?);
                for _ in 0..2 {
                    let n = r.count(1)?;
                    r.take(n)?;
                }
            }
            if mask & 4 != 0 {
                p.mode = r.varint()?;
            }
            if mask & 8 != 0 {
                p.listed = r.bool()?;
            }
            if mask & 16 != 0 {
                r.varint()?;
            }
            if mask & 32 != 0 {
                p.shown = r.opt(|r| java.read_text(r))?;
            }
            if mask & 64 != 0 {
                r.varint()?;
            }
            if mask & 128 != 0 {
                r.bool()?;
            }
            let changed = (&before.name, &before.shown, before.listed) != (&p.name, &p.shown, p.listed);
            let was = before.listed;
            self.players.list.insert(who, p.clone());
            if p.listed && changed {
                self.list(s, who);
            } else if was && !p.listed {
                self.unlist(s, who);
            }
        }
        Ok(())
    }
    /// Puts a player into the client's list. The client also takes the skin from there.
    fn list(&self, s: &mut Session, who: u128) {
        let Some(p) = self.players.list.get(&who) else { return };
        let own = s.uuid == Some(who);
        let entity = if own { Some(self.me) } else { self.entities.all.iter().find(|e| e.1.uuid == who).map(|e| *e.0) };
        // nobody nearby: some number that no entity has
        let id = entity.map_or(1 << 40 | who as u32 as i64, |e| self.id(e) as i64);
        let name = p.shown.clone().unwrap_or_else(|| self.boards.decorated(&p.name));
        let xuid = if who >> 64 == 0 { (who as u64).to_string() } else { String::new() };
        let mut w = Writer::new();
        w.uvar(1).uvar(1).u8(0).uuid(who).var64(id).str(&name).str(&xuid);
        if s.protocol >= versions::V26_60 {
            w.str("");
        }
        w.str("").i32(-1);
        let known = s.skins.borrow().get(&who).cloned();
        known.unwrap_or_else(|| Rc::new(Skin::simple(who))).write(&mut w, s.protocol);
        w.bool(false).bool(false).bool(false).i32(-1);
        s.send(ids::PlayerList, &w);
    }
    fn unlist(&self, s: &mut Session, who: u128) {
        s.send(ids::PlayerList, Writer::new().uvar(1).uvar(0).u8(1).uuid(who));
    }
    /// A team changed: these players have another name now.
    pub fn rename(&mut self, s: &mut Session, names: &[String]) {
        let who: Vec<u128> = self.players.list.iter().filter(|p| names.contains(&p.1.name)).map(|p| *p.0).collect();
        for w in who {
            if self.players.list[&w].listed {
                self.list(s, w);
            }
            let name = self.player_name(w).unwrap_or_default();
            if let Some((id, e)) = self.entities.all.iter_mut().find(|e| e.1.uuid == w) {
                let id = *id;
                e.looks.set(super::looks::data::NAME, super::looks::Data::Text(name));
                self.entities.touch(id);
            }
        }
    }
    /// What stands above a player's head. `None` if the list doesn't have the player.
    pub fn player_name(&self, who: u128) -> Option<String> {
        self.players.list.get(&who).map(|p| self.boards.decorated(&p.name))
    }
    pub fn player_mode(&self, who: u128) -> i32 {
        self.players.list.get(&who).map_or(0, |p| p.mode.clamp(0, 2))
    }
    /// The list has to know a player when the entity appears, with the entity's number. Says if it must be taken out again.
    pub fn before_spawn(&self, s: &mut Session, who: u128) {
        self.list(s, who);
    }
    pub fn after_spawn(&self, s: &mut Session, who: u128) {
        if self.players.list.get(&who).is_some_and(|p| !p.listed) {
            self.unlist(s, who);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_good_skins_are_passed_on() {
        let b = |d: &[u8]| crate::auth::base64(d);
        let mut v = json!({"SkinId": "x", "SkinImageWidth": 64, "SkinImageHeight": 64, "SkinData": b(&[9; 16384]), "ArmSize": "slim",
            "SkinResourcePatch": b(PLAIN.as_bytes()), "SkinGeometryData": b(b"null")});
        let s = Skin::read(&v).unwrap();
        assert!(s.slim && s.image.0 == 64 && s.geometry.is_empty() && s.patch == PLAIN);
        v["SkinImageWidth"] = json!(128);
        assert_eq!(Skin::read(&v), None);
        v["SkinImageWidth"] = json!(64);
        v["SkinGeometryData"] = json!(b(b"{broken"));
        assert_eq!(Skin::read(&v), None);
        v["SkinGeometryData"] = json!(b("[".repeat(100_000).as_bytes()));
        assert_eq!(Skin::read(&v), None);
        assert_ne!(Skin::simple(1), Skin::simple(1 << 19));
    }
}
