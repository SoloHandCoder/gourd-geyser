//! Digging, and what blocks do.
use super::Game;
use super::effects::event;
use crate::host::Ms;
use crate::ids;
use crate::io::{Bad, Reader, Writer};
use crate::java::{Java, JavaReader, JavaWriter, State};
use crate::nbt::Tag;
use crate::session::Session;
use std::collections::HashMap;

/// What Java calls the things a player does to a block.
pub mod act {
    pub const START: i32 = 0;
    pub const ABORT: i32 = 2;
    pub const FINISH: i32 = 3;
    pub const DROP_ALL: i32 = 4;
    pub const DROP_ONE: i32 = 5;
    pub const RELEASE: i32 = 6;
    pub const SWAP_HANDS: i32 = 8;
    pub const STAB: i32 = 9;
}
#[derive(Default)]
pub struct Dig {
    at: Option<[i32; 3]>,
    /// Broken at the first touch, so what the client says about it later is old.
    done: Option<[i32; 3]>,
    /// How much of the block breaks in a tick, as the client was told.
    speed: f32,
    /// Packets that change blocks are counted, and the server says how far it got.
    pub sequence: i32,
    /// When the cracks that others make were seen, and how far they were.
    others: HashMap<[i32; 3], (Ms, u8)>,
}
impl Dig {
    pub fn stop(&mut self) {
        let sequence = self.sequence;
        *self = Self { sequence, ..Self::default() };
    }
}
/// How fast a tool is, and what it is for.
fn tool(name: &str) -> (f32, &str) {
    let (material, kind) = name.rsplit_once('_').unwrap_or(("", name));
    let speed = match material {
        "wooden" => 2.0,
        "stone" => 4.0,
        "copper" => 5.0,
        "iron" => 6.0,
        "diamond" => 8.0,
        "netherite" => 9.0,
        "golden" => 12.0,
        _ => 1.0,
    };
    (speed, kind)
}
/// The tool for a block, judged by its name. Only the speed of the cracks depends on it: the server decides when it breaks.
fn best_tool(name: &str, needs: bool) -> &'static str {
    let has = |l: &[&str]| l.iter().any(|p| name.contains(p));
    if has(&["dirt", "sand", "gravel", "grass_block", "clay", "snow", "mud", "podzol", "mycelium", "farmland", "soul_soil", "powder"])
        && !has(&["stone", "brick"])
    {
        "shovel"
    } else if has(&["leaves", "hay_block", "sponge", "wart", "shroomlight", "sculk", "moss", "kelp_block", "target"]) {
        "hoe"
    } else if has(&[
        "log",
        "wood",
        "planks",
        "stem",
        "hyphae",
        "chest",
        "barrel",
        "crafting",
        "bookshelf",
        "ladder",
        "sign",
        "pumpkin",
        "melon",
        "bamboo",
        "lectern",
        "loom",
        "campfire",
        "banner",
        "beehive",
        "oak",
        "birch",
        "spruce",
        "jungle",
        "acacia",
        "cherry",
        "mangrove",
    ]) && !needs
    {
        "axe"
    } else if needs || has(&["ice", "piston", "furnace", "rail", "iron", "copper", "stone"]) {
        "pickaxe"
    } else {
        ""
    }
}

impl Game {
    /// The part of the block that breaks in one tick.
    fn dig_speed(&self, java: &Java, state: &State) -> f32 {
        let n = java.blocks.iter().position(|b| *b == state.name).unwrap_or(usize::MAX);
        let (hard, needs) = java.tables.hardness.get(n).copied().unwrap_or((1.0, false));
        if hard < 0.0 {
            return 0.0;
        }
        if hard == 0.0 {
            return 1.0;
        }
        let held = self.held();
        let (speed, kind) = tool(Java::name(&java.items, held.id));
        let fits = kind == best_tool(&state.name, needs);
        let mut speed = if fits { speed } else { 1.0 };
        let level = |name: &str| {
            let list = held.part(java, "enchantments").map_or(&[][..], Tag::list);
            list.iter().find(|e| Java::name(&java.enchantments, e.int("id")) == name).map_or(0, |e| e.int("value"))
        };
        if speed > 1.0 && level("efficiency") > 0 {
            speed += (level("efficiency").pow(2) + 1) as f32;
        }
        // Bedrock's numbers for haste and its opposite
        if let Some(n) = self.body.effects.get(&3) {
            speed *= 1.0 + 0.2 * (*n + 1) as f32;
        }
        if let Some(n) = self.body.effects.get(&4) {
            speed *= 0.3f32.powi((*n + 1).clamp(1, 4));
        }
        if !self.on_ground {
            speed /= 5.0;
        }
        (speed / hard / if fits || !needs { 30.0 } else { 100.0 }).min(1.0)
    }
    fn cracks(&self, s: &mut Session, what: i32, at: [i32; 3], speed: f32) {
        event(s, what, at.map(|c| c as f32), (65535.0 * speed) as i32);
    }
    /// The speed can change on the way, such as when the player lands.
    pub fn dig_tick(&mut self, s: &mut Session) {
        let Some(at) = self.dig.at else { return };
        let java = s.java.clone();
        let Some(state) = java.state(self.block(at)).filter(|b| !b.air) else {
            self.dig.at = None;
            return self.cracks(s, 3601, at, 0.0);
        };
        let speed = self.dig_speed(&java, state);
        if speed != self.dig.speed {
            self.dig.speed = speed;
            self.cracks(s, 3602, at, speed);
        }
    }
    pub fn dig_action(&mut self, s: &mut Session, what: i32, at: [i32; 3], face: i32) {
        const START: i32 = 0;
        const ABORT: i32 = 1;
        const STOP: i32 = 2;
        const PREDICT: i32 = 26;
        const CONTINUE: i32 = 27;
        match what {
            START | CONTINUE if self.dig.at != Some(at) => {
                self.dig_stop(s);
                self.dig.done = None;
                if let Some(id) = self.frame_at(at) {
                    s.to_java("attack", JavaWriter::new().varint(id));
                    self.entities.touch(id);
                    return;
                }
                self.dig_packet(s, act::START, at, face);
                if self.mode == 1 {
                    self.breaks(s, at, self.block(at));
                    self.dig.done = Some(at);
                    return;
                }
                let java = s.java.clone();
                let Some(state) = java.state(self.block(at)).filter(|b| !b.air) else { return };
                let speed = self.dig_speed(&java, state);
                if speed >= 1.0 {
                    self.breaks(s, at, self.block(at));
                    self.dig.done = Some(at);
                    return;
                }
                // dust from the side that is hit
                event(s, 3603 + face.clamp(0, 5), at.map(|c| c as f32), self.data.block(self.block(at)) as i32);
                self.dig.speed = speed;
                self.dig.at = Some(at);
                self.cracks(s, 3600, at, speed);
                s.to_java("punch", JavaWriter::new());
            }
            PREDICT => {
                if self.dig.done == Some(at) {
                    return;
                }
                if self.dig.at != Some(at) {
                    // the last block was left without a word
                    self.dig_action(s, START, at, face);
                    if self.dig.done == Some(at) || self.dig.at.is_none() {
                        return;
                    }
                }
                self.dig.at = None;
                self.breaks(s, at, self.block(at));
                self.dig_packet(s, act::FINISH, at, face);
                self.cracks(s, 3601, at, 0.0);
            }
            ABORT | STOP => self.dig_stop(s),
            _ => {}
        }
    }
    fn dig_stop(&mut self, s: &mut Session) {
        if let Some(at) = self.dig.at.take() {
            self.dig_packet(s, act::ABORT, at, 0);
            self.cracks(s, 3601, at, 0.0);
        }
    }
    pub fn dig_packet(&mut self, s: &mut Session, action: i32, at: [i32; 3], face: i32) {
        let n = match action {
            act::START | act::FINISH => {
                self.dig.sequence += 1;
                self.dig.sequence
            }
            _ => 0,
        };
        if n > 0 {
            self.broke(at);
        }
        s.to_java("player_action", JavaWriter::new().varint(action).pos(at).u8(face.clamp(0, 5) as u8).varint(n));
    }

    /// Lids, notes, bells and so on.
    pub fn block_event(&mut self, s: &mut Session, r: &mut JavaReader) -> Result<(), Bad> {
        let (at, a, b, block) = (r.pos()?, r.u8()?, r.u8()?, r.varint()?);
        let java = s.java.clone();
        let name = Java::name(&java.blocks, block);
        let Some(state) = java.state(self.block(at)).filter(|b| b.name == name) else { return Ok(()) };
        let send = |s: &mut Session, kind: i32, data: i32| s.send(ids::BlockEvent, Writer::new().block(at).var(kind).var(data));
        let tile = |s: &mut Session, id: &str, t: Tag| {
            let t = t.with("id", id).with("x", at[0]).with("y", at[1]).with("z", at[2]).with("isMovable", 1i8);
            let mut w = Writer::new();
            t.write_network(w.block(at));
            s.send(ids::BlockEntityData, &w);
        };
        match name {
            _ if name.ends_with("chest") || name.ends_with("shulker_box") => {
                if a == 1 {
                    send(s, 1, (b > 0) as i32);
                }
            }
            "note_block" => {
                let note = state.get("note").and_then(|n| n.parse().ok()).unwrap_or(0);
                send(s, 0, note);
            }
            "bell" => {
                // from Java's directions to south, west, north, east
                let side = [0, 0, 2, 0, 1, 3][b.min(5) as usize];
                tile(s, "Bell", Tag::map().with("Direction", side).with("Ringing", 1i8).with("Ticks", 0));
            }
            "piston" | "sticky_piston" => {
                let (from, to) = if a == 0 { (0.0, 1.0) } else { (1.0f32, 0.0f32) };
                let state = if a == 0 { 1i8 } else { 3 };
                let t = Tag::map()
                    .with("LastProgress", from)
                    .with("Progress", to)
                    .with("State", state)
                    .with("NewState", state)
                    .with("Sticky", (name == "sticky_piston") as i8)
                    .with("AttachedBlocks", Tag::List(vec![]))
                    .with("BreakBlocks", Tag::List(vec![]));
                tile(s, "PistonArm", t);
            }
            "end_gateway" | "spawner" if a == 1 => send(s, 1, 0),
            "decorated_pot" => {
                self.send_tile(s, at);
                // 0 something was put in, 1 it's full
                tile(s, "DecoratedPot", Tag::map().with("animation", if b == 0 { 2i8 } else { 1 }));
            }
            _ => {}
        }
        Ok(())
    }
    pub fn cracks_of_others(&mut self, s: &mut Session, r: &mut JavaReader) -> Result<(), Bad> {
        let (_who, at, stage) = (r.varint()?, r.pos()?, r.u8()?);
        if stage > 9 {
            self.dig.others.remove(&at);
            self.cracks(s, 3601, at, 0.0);
            return Ok(());
        }
        let old = self.dig.others.insert(at, (s.now, stage));
        // so long until the next tenth, if it goes on like this
        let speed = match old {
            Some((then, before)) if stage > before => (stage - before) as f32 * 0.1 / ((s.now - then) as f32 / 50.0).max(1.0),
            _ => 1.0 / 6000.0,
        };
        self.cracks(s, if old.is_none() { 3600 } else { 3602 }, at, speed.min(1.0));
        if self.dig.others.len() > 100 {
            self.dig.others.retain(|_, o| o.0 + 10_000 > s.now);
        }
        Ok(())
    }
    /// The button that takes the block or animal in front.
    pub fn pick(&mut self, s: &mut Session, id: u16, r: &mut Reader) -> Result<(), Bad> {
        if id == ids::BlockPickRequest {
            let at = r.block()?;
            match self.frame_at(at) {
                Some(e) => s.to_java("pick_item_from_entity", JavaWriter::new().varint(e)),
                None => s.to_java("pick_item_from_block", JavaWriter::new().pos(at)),
            }
        } else {
            let e = r.i64()?;
            s.to_java("pick_item_from_entity", JavaWriter::new().varint(self.java_id(e as u64)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools() {
        assert_eq!(tool("diamond_pickaxe"), (8.0, "pickaxe"));
        assert_eq!(tool("golden_axe"), (12.0, "axe"));
        assert_eq!(tool("stick"), (1.0, "stick"));
        assert_eq!((best_tool("stone", true), best_tool("oak_log", false), best_tool("dirt", false)), ("pickaxe", "axe", "shovel"));
        assert_eq!((best_tool("sandstone", true), best_tool("oak_leaves", false), best_tool("glass", false)), ("pickaxe", "hoe", ""));
    }
}
