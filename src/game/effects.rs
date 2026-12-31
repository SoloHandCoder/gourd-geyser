//! Sounds and particles.
use super::Game;
use crate::ids;
use crate::io::{Bad, Writer};
use crate::java::{Java, JavaReader};
use crate::session::Session;
use crate::tables::Particle;
use crate::versions;
use std::collections::HashMap;

/// Sounds that go on until they are stopped, by the block they come from.
#[derive(Default)]
pub struct Records(HashMap<[i32; 3], String>);

/// One of Bedrock's numbered events.
pub fn event(s: &mut Session, what: i32, at: [f32; 3], data: i32) {
    s.send(ids::LevelEvent, Writer::new().var(what).vec3(at).var(data));
}
/// Java's events that are only a sound: the number, the sound, how loud, how high.
const SOUNDS: [(i32, &str, f32, f32); 48] = [
    (1000, "block.dispenser.dispense", 1.0, 1.0),
    (1001, "block.dispenser.fail", 1.0, 1.2),
    (1002, "block.dispenser.launch", 1.0, 1.2),
    (1004, "entity.firework_rocket.shoot", 1.0, 1.2),
    (1009, "block.fire.extinguish", 0.5, 2.6),
    (1015, "entity.ghast.warn", 10.0, 1.0),
    (1016, "entity.ghast.shoot", 10.0, 1.0),
    (1017, "entity.ender_dragon.shoot", 10.0, 1.0),
    (1018, "entity.blaze.shoot", 2.0, 1.0),
    (1019, "entity.zombie.attack_wooden_door", 2.0, 1.0),
    (1020, "entity.zombie.attack_iron_door", 2.0, 1.0),
    (1021, "entity.zombie.break_wooden_door", 2.0, 1.0),
    (1022, "entity.wither.break_block", 2.0, 1.0),
    (1023, "entity.wither.spawn", 1.0, 1.0),
    (1024, "entity.wither.shoot", 2.0, 1.0),
    (1025, "entity.bat.takeoff", 0.05, 1.0),
    (1026, "entity.zombie.infect", 2.0, 1.0),
    (1027, "entity.zombie_villager.converted", 2.0, 1.0),
    (1028, "entity.ender_dragon.death", 5.0, 1.0),
    (1029, "block.anvil.destroy", 1.0, 1.0),
    (1030, "block.anvil.use", 1.0, 1.0),
    (1031, "block.anvil.land", 0.3, 1.0),
    (1032, "block.portal.travel", 0.25, 1.0),
    (1033, "block.chorus_flower.grow", 1.0, 1.0),
    (1034, "block.chorus_flower.death", 1.0, 1.0),
    (1035, "block.brewing_stand.brew", 1.0, 1.0),
    (1038, "block.end_portal.spawn", 1.0, 1.0),
    (1039, "entity.phantom.bite", 0.3, 1.0),
    (1040, "entity.zombie.converted_to_drowned", 2.0, 1.0),
    (1041, "entity.husk.converted_to_zombie", 2.0, 1.0),
    (1042, "block.grindstone.use", 1.0, 1.0),
    (1043, "item.book.page_turn", 1.0, 1.0),
    (1044, "block.smithing_table.use", 1.0, 1.0),
    (1045, "block.pointed_dripstone.land", 2.0, 1.0),
    (1046, "block.pointed_dripstone.drip_lava_into_cauldron", 2.0, 1.0),
    (1047, "block.pointed_dripstone.drip_water_into_cauldron", 2.0, 1.0),
    (1048, "entity.skeleton.converted_to_stray", 2.0, 1.0),
    (1049, "block.crafter.craft", 1.0, 1.0),
    (1050, "block.crafter.fail", 1.0, 1.0),
    (1051, "entity.wind_charge.throw", 0.5, 0.5),
    (1500, "block.composter.fill", 1.0, 1.0),
    (1501, "block.lava.extinguish", 0.5, 2.6),
    (1502, "block.redstone_torch.burnout", 0.5, 2.6),
    (1503, "block.end_portal_frame.fill", 1.0, 1.0),
    (1505, "item.bone_meal.use", 1.0, 1.0),
    (3000, "entity.generic.explode", 4.0, 0.7),
    (3001, "entity.ender_dragon.growl", 64.0, 1.0),
    (3007, "block.sculk_shrieker.shriek", 2.0, 1.0),
];
const EVAPORATE: i32 = 0x4000 | 5;
const HAPPY: i32 = 0x4000 | 32;
/// Java's events that are particles, and Bedrock's for them.
const PARTICLES: [(i32, i32); 25] = [
    (1500, 2005),
    (1501, EVAPORATE),
    (1502, EVAPORATE),
    (1503, EVAPORATE),
    (1504, 2028),
    (1505, 2005),
    (2002, 2002),
    (2003, 2003),
    (2004, 2004),
    (2006, 2003),
    (2007, 2002),
    (2009, EVAPORATE),
    (2010, 3609),
    (2011, HAPPY),
    (2012, HAPPY),
    (3000, 2025),
    (3002, 2033),
    (3003, 2030),
    (3004, 2031),
    (3005, 2032),
    (3011, 3612),
    (3012, 3612),
    (3013, 3611),
    (3019, 3615),
    (3020, 3616),
];

impl Game {
    /// Plays a sound by Bedrock's name.
    pub fn play(&self, s: &mut Session, name: &str, at: [f64; 3], volume: f32, pitch: f32) {
        let mut w = Writer::new();
        w.str(name).block(at.map(|c| (c * 8.0) as i32)).f32(volume).f32(pitch);
        if s.protocol < versions::V26_50 {
            w.uvar(0).bool(false);
        } else {
            w.var(0).bool(false).bool(false).bool(false);
        }
        if s.protocol >= versions::V26_70 {
            w.bool(false).bool(false);
        }
        s.send(ids::PlaySound, &w);
    }
    /// The same by Java's name.
    fn play_java(&self, s: &mut Session, name: &str, at: [f64; 3], volume: f32, pitch: f32) {
        let java = s.java.clone();
        match java.tables.sounds.get(name) {
            Some(known) if known.name.is_empty() => {}
            Some(known) => self.play(s, &known.name, at, volume * known.volume, pitch * known.pitch),
            // newer than the table, or from a resource pack
            None => self.play(s, name, at, volume, pitch),
        }
    }
    /// The little cloud when an item breaks or an egg hits something.
    pub fn puff(&self, s: &mut Session, at: [f64; 3], item: &str) {
        let (id, data) = {
            let i = self.data.item(s.java.item(item));
            (i.id as i32, i.data as i32)
        };
        const ITEM: i32 = 0x4000 | 14;
        event(s, ITEM, at.map(|c| c as f32), id << 16 | data);
    }
    fn particle(&self, s: &mut Session, p: &Particle, at: [f32; 3], data: i32) {
        match p {
            Particle::Named(n) => {
                let mut w = Writer::new();
                w.u8(self.dim.id as u8).var64(-1).vec3(at).str(n).bool(false);
                s.send(ids::SpawnParticleEffect, &w);
            }
            Particle::Event(n) => event(s, *n, at, data),
        }
    }
    /// A block that breaks, with its sound.
    pub fn breaks(&self, s: &mut Session, at: [i32; 3], state: i32) {
        if s.java.state(state).is_none_or(|b| b.air) {
            return;
        }
        event(s, 2001, at.map(|c| c as f32 + 0.5), self.data.block(state) as i32);
    }
    pub fn place_sound(&self, s: &mut Session, at: [i32; 3], state: i32) {
        let block = self.data.block(state) as i32;
        let mut w = Writer::new();
        w.str("place").vec3(at.map(|c| c as f32 + 0.5)).var(block).str("").bool(false).bool(false).i64(-1).bool(false);
        s.send(ids::LevelSoundEvent, &w);
    }
    pub fn effect(&mut self, s: &mut Session, name: &str, r: &mut JavaReader) -> Result<(), Bad> {
        let java = s.java.clone();
        /// A sound from the registry, or one with a name of its own.
        fn sound(java: &Java, r: &mut JavaReader) -> Result<String, Bad> {
            Ok(match r.varint()? {
                0 => (r.id()?.to_owned(), r.opt(|r| r.f32())?).0,
                n => Java::name(&java.sounds, n - 1).to_owned(),
            })
        }
        match name {
            "sound" => {
                let name = sound(&java, r)?;
                r.varint()?;
                let at = [r.i32()?, r.i32()?, r.i32()?].map(|c| c as f64 / 8.0);
                self.play_java(s, &name, at, r.f32()?, r.f32()?);
            }
            "sound_entity" => {
                let name = sound(&java, r)?;
                r.varint()?;
                let id = r.varint()?;
                let at = if id == self.me { Some(self.pos) } else { self.entities.all.get(&id).map(|e| e.pos) };
                if let Some(at) = at {
                    self.play_java(s, &name, at, r.f32()?, r.f32()?);
                }
            }
            "stop_sound" => {
                let flags = r.u8()?;
                if flags & 1 != 0 {
                    r.varint()?;
                }
                let name = if flags & 2 != 0 { Some(r.id()?) } else { None };
                let name = name.map(|n| java.tables.sounds.get(n).map_or(n, |s| &s.name));
                s.send(ids::StopSound, Writer::new().str(name.unwrap_or("")).bool(name.is_none()).bool(false));
            }
            "level_event" => {
                let (what, at, data, everywhere) = (r.i32()?, r.pos()?, r.i32()?, r.bool()?);
                self.level_event(s, what, at, data, everywhere);
            }
            "level_particles" => {
                let kind = r.varint()?;
                let color = super::looks::particle_options(&java, kind, r)?;
                (r.bool()?, r.bool()?);
                let at = r.vec3()?.map(|c| c as f32);
                let spread = [r.f32()?, r.f32()?, r.f32()?];
                (r.f32()?, r.f32()?, r.f32()?);
                let count = r.varint()?;
                let Some(Some(p)) = java.tables.particles.get(kind as usize) else { return Ok(()) };
                // Bedrock's effects are bigger than one particle, and each is a packet of its own
                let mut chance = self.particles_seed(count as u32 ^ kind as u32);
                for _ in 0..count.clamp(1, 16) {
                    let at = std::array::from_fn(|i| at[i] + spread[i] * chance());
                    let data = match Java::name(&java.particles, kind) {
                        n if n.contains("block") || n.contains("dust_pillar") => color.map_or(0, |c| self.data.block(c) as i32),
                        _ => color.unwrap_or(0),
                    };
                    self.particle(s, p, at, data);
                }
            }
            "explode" => {
                let at = r.vec3()?;
                let (power, _blocks) = (r.f32()?, r.i32()?);
                const BIG: i32 = 2025;
                const GUST: i32 = 3614;
                if r.bool()? {
                    let kind = r.varint()?;
                    super::looks::particle_options(&java, kind, r)?;
                    let gust = Java::name(&java.particles, kind).starts_with("gust");
                    let size = if gust { 0 } else { (power * 10.0).clamp(1.0, 1000.0) as i32 };
                    event(s, if gust { GUST } else { BIG }, at.map(|c| c as f32), size);
                }
                if r.bool()? {
                    self.play_java(s, &sound(&java, r)?, at, 4.0, 0.7);
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn particles_seed(&self, seed: u32) -> impl FnMut() -> f32 + use<> {
        let mut n = seed.wrapping_mul(0x9E37_79B9) | 1;
        move || {
            n ^= n << 13;
            n ^= n >> 17;
            n ^= n << 5;
            n as f32 / u32::MAX as f32 * 2.0 - 1.0
        }
    }
    fn level_event(&mut self, s: &mut Session, what: i32, at: [i32; 3], data: i32, everywhere: bool) {
        const RECORD: i32 = 1010;
        const NO_RECORD: i32 = 1011;
        const BREAK: i32 = 2001;
        const SMOKE: i32 = 2000;
        let java = s.java.clone();
        let middle = at.map(|c| c as f64 + 0.5);
        match what {
            BREAK => return self.breaks(s, at, data),
            RECORD => {
                let song = Java::name(&java.songs, data);
                let name = java.tables.sound(&format!("music_disc.{song}")).map_or(format!("record.{song}"), |k| k.name.clone());
                self.play(s, &name, middle, 4.0, 1.0);
                self.records.0.insert(at, name);
            }
            NO_RECORD => {
                if let Some(name) = self.records.0.remove(&at) {
                    s.send(ids::StopSound, Writer::new().str(&name).bool(false).bool(false));
                }
            }
            SMOKE => {
                // from Java's faces to places in a square around the middle
                let (n, up) = [(4, -0.9), (4, 0.5), (1, -0.2), (7, -0.2), (3, -0.2), (5, -0.2)][data.clamp(0, 5) as usize];
                let side = [[0.0, 0.0], [0.0, 0.0], [0.0, -0.7], [0.0, 0.7], [-0.7, 0.0], [0.7, 0.0]][data.clamp(0, 5) as usize];
                event(s, 2000, [middle[0] as f32 + side[0], middle[1] as f32 + up, middle[2] as f32 + side[1]], n);
            }
            _ => {}
        }
        if let Some((_, name, volume, pitch)) = SOUNDS.iter().find(|e| e.0 == what) {
            // things that everybody hears come from where the player is
            let from = if everywhere { self.pos } else { middle };
            self.play_java(s, name, from, *volume, *pitch);
        }
        if let Some((_, p)) = PARTICLES.iter().find(|e| e.0 == what) {
            let data = match what {
                // the color of a potion
                2002 | 2007 => data | 0xFFu32.wrapping_shl(24) as i32,
                1505 | 3013 | 3019 => data,
                _ => 0,
            };
            event(s, *p, middle.map(|c| c as f32), data);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_are_known() {
        let t = crate::tables::Tables::new(&[], &[], &[], &[]);
        let missing: Vec<&str> = SOUNDS.iter().map(|s| s.1).filter(|n| !t.sounds.contains_key(*n)).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }
}
