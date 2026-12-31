//! Right clicks and hits: placing blocks, eating, fighting.
use super::Game;
use super::blocks::act;
use crate::host::Ms;
use crate::io::{Bad, Reader};
use crate::java::{Java, JavaWriter};
use crate::session::Session;
use crate::versions;

#[derive(Default)]
pub struct Using {
    /// The last click on a block: when, where and on which side.
    clicked: Option<(Ms, [i32; 3], i32)>,
    /// Where the last window can have come from.
    pub touched: Option<[i32; 3]>,
}
/// An item in a packet from the client. The server knows better what it is, so only the kind is kept.
pub fn read_item(r: &mut Reader) -> Result<i16, Bad> {
    let (id, _, _) = (r.i16()?, r.u16()?, r.uvar()?);
    if r.bool()? {
        r.var()?;
    }
    (r.uvar()?, r.blob()?);
    Ok(id)
}
/// Changes that old clients made themselves.
struct Change {
    /// 2 is the world.
    source: u32,
    flags: u32,
    slot: u32,
    from: i16,
    to: i16,
    to_count: u16,
}
fn changes(r: &mut Reader, old: bool) -> Result<Vec<Change>, Bad> {
    let there = |r: &mut Reader| -> Result<bool, Bad> { if old && !r.bool()? { Ok(false) } else { r.bool() } };
    let mut list = vec![];
    for _ in 0..r.count(4)?.min(100) {
        let source = r.uvar()?;
        if there(r)? {
            r.i8()?;
        }
        let flags = if there(r)? { r.uvar()? } else { 0 };
        let slot = r.uvar()?;
        let from = read_item(r)?;
        let before = *r;
        let to = read_item(r)?;
        let to_count = u16::from_le_bytes([before.0[2], before.0[3]]);
        list.push(Change { source, flags, slot, from, to, to_count });
    }
    Ok(list)
}
/// The number of the request that these changes belong to, if any.
fn legacy(r: &mut Reader) -> Result<(), Bad> {
    r.var()?;
    if r.bool()? {
        for _ in 0..r.count(2)?.min(100) {
            (r.u8()?, r.blob()?);
        }
    }
    Ok(())
}
/// A click with an item.
struct Click {
    /// 0 on a block, 1 in the air, 3 a stab
    action: i32,
    at: [i32; 3],
    face: i32,
    slot: i32,
    item: i16,
    point: [f32; 3],
}
fn click(r: &mut Reader, protocol: u32) -> Result<Click, Bad> {
    let action = r.var()?;
    r.u8()?;
    let (at, face, slot) = (r.block()?, r.u8()? as i32, r.var()?);
    if protocol >= versions::V26_50 {
        r.u8()?;
    }
    let item = read_item(r)?;
    let (_, point) = (r.vec3()?, r.vec3()?);
    (r.uvar()?, r.u8()?, r.u8()?);
    Ok(Click { action, at, face, slot, item, point })
}

impl Game {
    pub fn item_use_in_input(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        let old = s.protocol < versions::V26_50;
        legacy(r)?;
        if !old || r.bool()? && r.bool()? {
            changes(r, old)?;
        }
        let c = click(r, s.protocol)?;
        self.click(s, c);
        Ok(())
    }
    pub fn transaction(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        let old = s.protocol < versions::V26_50;
        legacy(r)?;
        if old {
            r.bool()?;
        }
        let kind = r.uvar()?;
        if old {
            r.bool()?;
        }
        let list = changes(r, old)?;
        match kind {
            // the button that drops an item, outside of the inventory
            0 => {
                if let [a, b] = &list[..] {
                    let (world, own) = if a.source == 2 { (a, b) } else { (b, a) };
                    if world.source == 2 && world.flags == 0 && own.source != 2 && world.to != 0 {
                        s.debug(|| format!("drops {} of slot {} (had {}, now {})", world.to_count, own.slot, own.from, own.to));
                        self.drop_from_hotbar(s, own.slot as usize, world.to_count > 1);
                    }
                }
            }
            2 => {
                let c = click(r, s.protocol)?;
                self.click(s, c);
            }
            3 => {
                let (who, action, slot) = (r.uvar64()?, r.var()?, r.var()?);
                if s.protocol >= versions::V26_60 {
                    r.u8()?;
                }
                read_item(r)?;
                let (_, point) = (r.vec3()?, r.vec3()?);
                self.hold(s, slot);
                self.click_entity(s, self.java_id(who), action, point);
            }
            4 => {
                let (action, slot) = (r.var()?, r.var()?);
                self.hold(s, slot);
                if action == 0 {
                    self.dig_packet(s, act::RELEASE, [0; 3], 0);
                }
            }
            // the client thinks that something is wrong with the inventory
            1 => self.send_inventory(s),
            _ => {}
        }
        Ok(())
    }
    fn click_entity(&mut self, s: &mut Session, id: i32, action: i32, point: [f32; 3]) {
        let java = s.java.clone();
        let Some(e) = self.entities.all.get(&id) else { return };
        let is_dragon = e.kind(&java).is_some_and(|k| k.name == "ender_dragon");
        match action {
            0 | 2 => {
                let point = if point.iter().all(|c| c.is_finite()) { point } else { [0.0; 3] };
                let near = |i: usize| (point[i] as f64 - e.pos[i]).clamp(-3.0, 3.0);
                let at = [near(0), near(1), near(2)];
                // the other hand gets its turn if this one is empty
                let hands = if self.held().is_empty() && !self.off_hand().is_empty() { 2 } else { 1 };
                for hand in 0..hands {
                    s.to_java("interact", JavaWriter::new().varint(id).varint(hand).small_vec3(at));
                }
            }
            1 => {
                // Java's dragon consists of parts, and the body is the third
                let id = if is_dragon { id + 3 } else { id };
                s.to_java("attack", JavaWriter::new().varint(id));
                s.to_java("punch", JavaWriter::new());
            }
            _ => {}
        }
    }
    fn click(&mut self, s: &mut Session, c: Click) {
        self.hold(s, c.slot);
        let java = s.java.clone();
        let held = self.held().clone();
        let name = Java::name(&java.items, held.id);
        if c.action <= 1 && c.item != (if held.is_empty() { 0 } else { self.data.item(held.id).id }) {
            s.debug(|| format!("clicks with item {}, but holds {name}", c.item));
            self.resend_held(s);
            if c.action == 0 {
                self.resend_around(s, c.at, c.face);
            }
            return;
        }
        let empties = name.ends_with("bucket") && !matches!(name, "milk_bucket" | "powder_snow_bucket");
        match c.action {
            0 => {
                // holding a finger on a block sends this many times
                if self.using.clicked.is_some_and(|(then, at, face)| s.now < then + 110 && (at, face) == (c.at, c.face)) {
                    return self.resend_held(s);
                }
                self.using.clicked = Some((s.now, c.at, c.face));
                self.using.touched = Some(c.at);
                if let Some(id) = self.frame_at(c.at) {
                    self.click_entity(s, id, 0, [0.0; 3]);
                    return self.entities.touch(id);
                }
                if !(0..6).contains(&c.face) || c.point.iter().any(|p| !p.is_finite() || !(-1.0..=2.0).contains(p)) {
                    self.resend_held(s);
                    return self.resend_around(s, c.at, c.face);
                }
                self.dig.sequence += 1;
                let point = c.point.map(|p| p.clamp(0.0, 1.0));
                let w = JavaWriter::new().varint(0).pos(c.at).varint(c.face).f32(point[0]).f32(point[1]).f32(point[2]);
                s.to_java("use_item_on", w.bool(false).bool(false).varint(self.dig.sequence));
                self.asked_for(s.now, c.at, c.face);
                let cauldron = java.state(self.block(c.at)).is_some_and(|b| b.name.ends_with("cauldron"));
                let on_water = name.ends_with("_boat") || name.ends_with("_raft") || matches!(name, "lily_pad" | "frogspawn" | "glass_bottle");
                // Java does this by looking, not by clicking
                if (on_water || empties) && !cauldron {
                    let eyes = self.view();
                    let d: [f64; 3] = std::array::from_fn(|i| c.at[i] as f64 + point[i] as f64 - eyes[i] as f64);
                    let yaw = (-d[0]).atan2(d[2]).to_degrees() as f32;
                    let pitch = (-d[1]).atan2(d[0].hypot(d[2])).to_degrees() as f32;
                    self.use_in_air(s, 0, yaw, pitch);
                }
            }
            1 => {
                if name == "shield" || empties || name == "glass_bottle" || name.ends_with("_spawn_egg") {
                    return;
                }
                self.use_in_air(s, 0, self.yaw, self.pitch);
                if held.is_empty() && !self.off_hand().is_empty() {
                    self.use_in_air(s, 1, self.yaw, self.pitch);
                }
            }
            3 => {
                self.dig_packet(s, act::STAB, [0; 3], 0);
                s.to_java("punch", JavaWriter::new());
            }
            _ => {}
        }
    }
    pub fn use_in_air(&mut self, s: &mut Session, hand: i32, yaw: f32, pitch: f32) {
        self.dig.sequence += 1;
        s.to_java("use_item", JavaWriter::new().varint(hand).varint(self.dig.sequence).f32(yaw).f32(pitch));
    }
    /// The client has already drawn what it thinks will happen here.
    fn resend_around(&self, s: &mut Session, at: [i32; 3], face: i32) {
        self.resend_block(s, at);
        self.resend_block(s, beside(at, face));
    }
    pub fn interact(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        const LEAVE: u8 = 3;
        const INVENTORY: u8 = 6;
        match r.u8()? {
            LEAVE => self.get_off(s),
            INVENTORY => {
                let java = s.java.clone();
                // animals with a chest or a saddle have a window of their own
                match self.vehicle(&java) {
                    Some((_, k))
                        if ["horse", "donkey", "mule", "llama", "camel", "nautilus", "chest_boat", "chest_raft"]
                            .iter()
                            .any(|n| k.name.ends_with(n)) =>
                    {
                        s.to_java("player_command", JavaWriter::new().varint(self.me).varint(5).varint(0));
                    }
                    _ => self.open_own(s),
                }
            }
            _ => {}
        }
        Ok(())
    }
    pub fn swings(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        // while digging and when hitting, the swing is part of that
        if r.u8()? == 1 {
            s.to_java("punch", JavaWriter::new());
        }
        Ok(())
    }
}
/// The block next to one, by Java's numbers of the sides.
pub fn beside(at: [i32; 3], face: i32) -> [i32; 3] {
    let mut p = at;
    let (axis, step) = [(1, -1), (1, 1), (2, -1), (2, 1), (0, -1), (0, 1)][face.clamp(0, 5) as usize];
    p[axis] = p[axis].wrapping_add(step);
    p
}
