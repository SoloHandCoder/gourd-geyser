//! Everything that moves, and the player's own body.
use super::Game;
use super::looks::{self, Around, Data, Looks, data, flag};
use crate::io::{Bad, Writer};
use crate::items::{Shown, Stack};
use crate::java::{Java, JavaReader, JavaWriter};
use crate::nbt::Tag;
use crate::session::Session;
use crate::tables::Kind;
use crate::{ids, versions};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, Default)]
pub struct Entity {
    /// Java's number of the kind.
    pub kind: i32,
    pub uuid: u128,
    pub pos: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub head: f32,
    pub speed: [f64; 3],
    pub on_ground: bool,
    pub number: i32,
    pub looks: Looks,
    /// The looks that the client knows, if it knows the entity.
    shown: Option<Looks>,
    /// In Java's order: hands, feet, legs, chest, head, body, saddle.
    pub equipment: [Stack; 8],
    pub dressed: bool,
    pub item: Stack,
    pub name: Option<String>,
    pub pose: i32,
    pub scale: f32,
    /// What the attribute says about the size.
    pub grown: f32,
    pub health: f32,
    pub bed: Option<[i32; 3]>,
    pub vehicle: Option<i32>,
    pub riders: Vec<i32>,
    pub direction: i32,
    pub collar: i8,
    pub genes: [i32; 2],
    pub invisible: bool,
    /// Always invisible, because Bedrock only has something else to show its name with.
    pub hidden: bool,
    pub stung: bool,
    /// Where a picture hangs as a block.
    frame: Option<[i32; 3]>,
}
impl Entities {
    /// Its looks changed; the client will be told.
    pub fn touch(&mut self, id: i32) {
        self.changed.insert(id);
    }
}
#[derive(Default)]
pub struct Entities {
    pub all: HashMap<i32, Entity>,
    /// Who changed since the last look at them.
    changed: HashSet<i32>,
    frames: HashMap<[i32; 3], i32>,
}
/// The player's own condition.
#[derive(Debug)]
pub struct Body {
    pub health: f32,
    pub max_health: f32,
    pub food: i32,
    pub saturation: f32,
    pub absorption: f32,
    pub level: i32,
    pub progress: f32,
    /// Blocks in a tick.
    pub speed: f32,
    /// How many attacks in a second, and how fast blocks break.
    pub attack_speed: f32,
    pub flying: bool,
    pub may_fly: bool,
    pub invulnerable: bool,
    pub fly_speed: f32,
    /// Bedrock's numbers of the effects with their levels.
    pub effects: HashMap<i32, i32>,
}
impl Default for Body {
    fn default() -> Self {
        Self {
            health: 20.0,
            max_health: 20.0,
            food: 20,
            saturation: 5.0,
            absorption: 0.0,
            level: 0,
            progress: 0.0,
            speed: 0.1,
            attack_speed: 4.0,
            flying: false,
            may_fly: false,
            invulnerable: false,
            fly_speed: 0.05,
            effects: HashMap::new(),
        }
    }
}
/// Bedrock's numbers of the effects, by Java's name.
fn effect(name: &str) -> i32 {
    const NAMES: [&str; 37] = [
        "",
        "speed",
        "slowness",
        "haste",
        "mining_fatigue",
        "strength",
        "instant_health",
        "instant_damage",
        "jump_boost",
        "nausea",
        "regeneration",
        "resistance",
        "fire_resistance",
        "water_breathing",
        "invisibility",
        "blindness",
        "night_vision",
        "hunger",
        "weakness",
        "poison",
        "wither",
        "health_boost",
        "absorption",
        "saturation",
        "levitation",
        "",
        "conduit_power",
        "slow_falling",
        "bad_omen",
        "hero_of_the_village",
        "darkness",
        "trial_omen",
        "wind_charged",
        "weaving",
        "oozing",
        "infested",
        "raid_omen",
    ];
    // one that only Bedrock has is at 25: a deadlier poison
    NAMES.iter().position(|n| *n == name).unwrap_or(0) as i32
}
const BOATS: [&str; 11] = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "bamboo", "cherry", "pale_oak", "poplar"];
fn angle(b: u8) -> f32 {
    b as i8 as f32 * 360.0 / 256.0
}
fn turn(degrees: f32) -> u8 {
    (degrees / 360.0 * 256.0).floor() as i32 as u8
}

impl Entity {
    pub fn kind<'a>(&self, java: &'a Java) -> Option<&'a Kind> {
        java.tables.kinds.get(self.kind as usize)
    }
    /// Where Bedrock says that it is.
    fn place(&self, k: &Kind) -> [f32; 3] {
        [self.pos[0] as f32, self.pos[1] as f32 + k.offset, self.pos[2] as f32]
    }
    /// Boats look to their side in Bedrock.
    fn direction(&self, k: &Kind) -> (f32, f32) {
        if k.is_boat() { (self.yaw + 90.0, self.yaw + 90.0) } else { (self.yaw, self.head) }
    }
}
/// The looks that everything has to begin with.
pub fn first_looks(k: &Kind) -> Looks {
    let mut l = Looks::default();
    for f in [flag::HAS_GRAVITY, flag::HAS_COLLISION, flag::SHOW_NAME, flag::CAN_CLIMB, flag::HIDDEN_WHEN_INVISIBLE, flag::BREATHING] {
        l.flag(f, true);
    }
    l.set(data::SCALE, Data::Float(1.0));
    l.set(data::COLOR, Data::Byte(0));
    l.set(data::AIR, Data::Short(300));
    l.set(data::AIR_MAX, Data::Short(300));
    l.set(data::WIDTH, Data::Float(k.width));
    l.set(data::HEIGHT, Data::Float(k.height));
    if k.is_living() {
        l.set(data::STRUCTURE, Data::Int(1));
    }
    l
}
/// How far above the vehicle's feet a rider sits, without the rider's own size.
fn seat(vehicle: &Kind, baby: bool, height: f32) -> f32 {
    match vehicle.name.as_str() {
        n if n.ends_with("_raft") => 0.25,
        _ if vehicle.is_boat() => -0.1,
        n if n.contains("minecart") => 0.0,
        "camel" | "camel_husk" => height - if baby { 0.35 } else { 0.6 },
        "cave_spider" | "chicken" | "spider" => height * 0.5,
        "donkey" | "mule" => height * 0.75 - 0.25,
        "llama" | "trader_llama" => height * 0.6,
        "hoglin" | "zoglin" => height - if baby { 0.2 } else { 0.15 },
        "piglin" => height * 0.92,
        "phantom" => height * 0.35,
        "player" | "mannequin" => height - vehicle.offset,
        "ravager" => 2.1,
        "skeleton_horse" => height * 0.75 - 0.1875,
        "sniffer" => 1.8,
        "strider" => height - 0.19,
        "happy_ghast" => 3.4,
        _ => height * 0.75,
    }
}
fn sits(rider: &Kind, baby: bool) -> f32 {
    match rider.name.as_str() {
        "player" => -0.35 + rider.offset,
        "allay" | "vex" => 0.4,
        "skeleton" | "stray" | "wither_skeleton" | "bogged" | "parched" | "frostbite" => -0.6,
        "armor_stand" | "endermite" | "silverfish" => 0.1,
        "piglin" | "piglin_brute" | "zombified_piglin" => {
            if baby {
                -0.05
            } else {
                -0.45
            }
        }
        "zombie" | "husk" | "drowned" | "zombie_villager" => {
            if baby {
                0.0
            } else {
                -0.45
            }
        }
        "evoker" | "illusioner" | "pillager" | "ravager" | "vindicator" | "witch" => -0.45,
        // animals
        _ if rider.data.get(17).is_some_and(|d| d == "baby") && !rider.name.contains("villager") => 0.14,
        _ => 0.0,
    }
}
/// One attribute for "UpdateAttributes".
pub fn attribute(w: &mut Writer, name: &str, min: f32, max: f32, now: f32, usual: f32) {
    w.f32(min).f32(max).f32(now).f32(min).f32(max).f32(usual).str(name).uvar(0);
}

impl Game {
    pub fn entity(&mut self, s: &mut Session, name: &str, r: &mut JavaReader) -> Result<(), Bad> {
        match name {
            "add_entity" => {
                let id = r.varint()?;
                let mut e = Entity { uuid: r.u128()?, kind: r.varint()?, pos: r.vec3()?, speed: r.small_vec3()?, ..Entity::default() };
                (e.pitch, e.yaw, e.head) = (angle(r.u8()?), angle(r.u8()?), angle(r.u8()?));
                e.number = r.varint()?;
                self.add_entity(s, id, e);
            }
            "remove_entities" => {
                for _ in 0..r.count(1)? {
                    let id = r.varint()?;
                    self.remove_entity(s, id);
                }
            }
            "move_entity_pos" | "move_entity_pos_rot" => {
                let (id, ground) = (r.varint()?, r.varint()? & 1 != 0);
                let d = [r.i16()?, r.i16()?, r.i16()?].map(|d| d as f64 / 4096.0);
                let turn = if name.ends_with("rot") { Some((angle(r.u8()?), angle(r.u8()?))) } else { None };
                self.move_entity(s, id, |e| {
                    e.pos = [0, 1, 2].map(|i| e.pos[i] + d[i]);
                    (e.yaw, e.pitch) = turn.unwrap_or((e.yaw, e.pitch));
                    e.on_ground = ground;
                });
            }
            "move_entity_rot" => {
                let (id, ground, yaw, pitch) = (r.varint()?, r.bool()?, angle(r.u8()?), angle(r.u8()?));
                self.move_entity(s, id, |e| (e.on_ground, e.yaw, e.pitch) = (ground, yaw, pitch));
            }
            "rotate_head" => {
                let (id, head) = (r.varint()?, angle(r.u8()?));
                self.move_entity(s, id, |e| e.head = head);
            }
            "entity_position_sync" => {
                let (id, _, pos) = (r.varint()?, r.varint()?, r.vec3()?);
                let (yaw, pitch, head, ground) = (r.f32()?, r.f32()?, r.f32()?, r.bool()?);
                self.move_entity(s, id, |e| (e.pos, e.yaw, e.pitch, e.head, e.on_ground) = (pos, yaw, pitch, head, ground));
            }
            "teleport_entity" => {
                let (id, pos, _, yaw, pitch, flags, ground) = (r.varint()?, r.vec3()?, r.vec3()?, r.f32()?, r.f32()?, r.i32()?, r.bool()?);
                self.move_entity(s, id, |e| {
                    e.pos = [0, 1, 2].map(|i| if flags & 1 << i != 0 { e.pos[i] + pos[i] } else { pos[i] });
                    e.yaw = if flags & 8 != 0 { e.yaw + yaw } else { yaw };
                    e.pitch = if flags & 16 != 0 { e.pitch + pitch } else { pitch };
                    e.on_ground = ground;
                });
            }
            "set_entity_motion" => {
                let (id, v) = (r.varint()?, r.small_vec3()?);
                let known = id == self.me || self.entities.all.get(&id).is_some_and(|e| e.shown.is_some());
                if known {
                    s.send(ids::SetEntityMotion, Writer::new().uvar64(self.id(id)).vec3(v.map(|c| c as f32)).uvar64(0));
                }
                if let Some(e) = self.entities.all.get_mut(&id) {
                    e.speed = v;
                }
            }
            "set_entity_data" => {
                let id = r.varint()?;
                let list = looks::read(&s.java.clone(), r);
                self.entity_data(s, id, list);
            }
            "set_equipment" => {
                let id = r.varint()?;
                let java = s.java.clone();
                let mut list = vec![];
                loop {
                    let slot = r.u8()?;
                    list.push((slot as usize & 127, Stack::read(&java, r)?));
                    if slot < 128 {
                        break;
                    }
                }
                let Some(e) = self.entities.all.get_mut(&id) else { return Ok(()) };
                for (slot, item) in list {
                    if let Some(place) = e.equipment.get_mut(slot) {
                        *place = item;
                    }
                }
                e.looks.flag(flag::SADDLED, !e.equipment[7].is_empty());
                e.dressed = true;
                self.entities.changed.insert(id);
            }
            "set_entity_link" => {
                let (id, holder) = (r.i32()?, r.i32()?);
                let holder = if holder > 0 { self.id(holder) as i64 } else { -1 };
                if let Some(e) = self.entities.all.get_mut(&id) {
                    e.looks.set(data::LEASH_HOLDER, Data::Long(holder));
                    e.looks.flag(flag::LEASHED, holder >= 0);
                    self.entities.changed.insert(id);
                }
            }
            "set_passengers" => {
                let id = r.varint()?;
                let list = (0..r.count(1)?).map(|_| r.varint()).collect::<Result<Vec<_>, _>>()?;
                self.passengers(s, id, list);
            }
            "take_item_entity" => {
                let (item, who) = (r.varint()?, r.varint()?);
                let orb = self.entities.all.get(&item).and_then(|e| e.kind(&s.java)).is_some_and(|k| k.name == "experience_orb");
                if orb {
                    self.play(s, "random.orb", self.pos, 0.1, 1.0);
                } else {
                    s.send(ids::TakeItemEntity, Writer::new().uvar64(self.id(item)).uvar64(self.id(who)));
                }
            }
            "swing_animation" => {
                let (id, hand) = (r.varint()?, r.varint()?);
                if hand == 0 {
                    self.animate(s, id, 1, 0.0, 0);
                } else {
                    let mut w = Writer::new();
                    w.str("animation.player.attack.rotations.offhand").str("").str("").i32(0).str("").f32(0.0).uvar(1).uvar64(self.id(id));
                    s.send(ids::AnimateEntity, &w);
                }
            }
            "animate" => {
                let (id, what) = (r.varint()?, r.u8()?);
                match what {
                    1 => self.animate(s, id, 4, 55.0, 0),
                    2 => self.animate(s, id, 5, 15.0, 0),
                    // woke up
                    0 => self.animate(s, id, 3, 0.0, 0),
                    _ => {}
                }
            }
            "hurt_animation" | "damage_event" => {
                let id = r.varint()?;
                // the first one only says from where the player was hit
                if name == "damage_event" && (id == self.me || self.entities.all.contains_key(&id)) {
                    self.entity_event(s, id, 2, 0);
                }
            }
            "entity_event" => {
                let (id, what) = (r.i32()?, r.u8()?);
                self.java_event(s, id, what);
            }
            _ => {}
        }
        Ok(())
    }

    // ---- appearing and disappearing ----

    fn add_entity(&mut self, s: &mut Session, id: i32, mut e: Entity) {
        self.remove_entity(s, id);
        let java = s.java.clone();
        let Some(k) = e.kind(&java) else { return };
        e.looks = first_looks(k);
        (e.scale, e.grown, e.health) = (1.0, 1.0, 20.0);
        match k.name.as_str() {
            "falling_block" => e.looks.set(data::VARIANT, Data::Int(self.data.block(e.number) as i32)),
            "fishing_bobber" => e.looks.set(data::OWNER, Data::Long(self.id(e.number) as i64)),
            "area_effect_cloud" => {
                for (n, v) in [(data::CLOUD_RADIUS, 3.0), (data::CLOUD_RATE, 0.0), (data::CLOUD_ON_PICKUP, 0.0)] {
                    e.looks.set(n, Data::Float(v));
                }
                for (n, v) in [(data::CLOUD_DURATION, i32::MAX), (data::CLOUD_WAITING, 0)] {
                    e.looks.set(n, Data::Int(v));
                }
            }
            "text_display" | "interaction" => {
                e.hidden = true;
                e.looks.flag(flag::INVISIBLE, true);
                e.looks.set(data::WIDTH, Data::Float(0.0));
                e.looks.set(data::HEIGHT, Data::Float(0.0));
                e.looks.set(data::ALWAYS_SHOW_NAME, Data::Byte(1));
                e.looks.flag(flag::ALWAYS_SHOW_NAME, true);
            }
            "item_frame" | "glow_item_frame" | "painting" => e.direction = e.number,
            n if n.contains("minecart") => {
                let block = match n {
                    "furnace_minecart" => "furnace",
                    "spawner_minecart" => "spawner",
                    _ => "",
                };
                if let Some(i) = java.states.iter().position(|b| b.name == block) {
                    e.looks.set(data::CUSTOM_DISPLAY, Data::Byte(1));
                    e.looks.set(data::DISPLAY_BLOCK, Data::Int(self.data.block(i as i32) as i32));
                    e.looks.set(data::DISPLAY_OFFSET, Data::Int(6));
                }
            }
            n if k.is_boat() => {
                let wood = n.trim_end_matches("_boat").trim_end_matches("_raft").trim_end_matches("_chest");
                e.looks.set(data::VARIANT, Data::Int(BOATS.iter().position(|b| *b == wood).unwrap_or(0) as i32));
                e.looks.set(data::BUOYANT, Data::Byte(1));
                e.looks.set(data::BUOYANCY, Data::Text(BUOYANCY.into()));
                e.looks.flag(flag::COLLIDABLE, true);
            }
            "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse" | "camel" | "camel_husk" => {
                e.looks.flag(flag::WASD_CONTROLLED, true);
                e.looks.flag(flag::CAN_POWER_JUMP, true);
                e.looks.set(data::CONTAINER_KIND, Data::Byte(12));
                e.looks.set(data::CONTAINER_SIZE, Data::Int(2));
            }
            "llama" | "trader_llama" => {
                e.looks.set(data::CONTAINER_KIND, Data::Byte(12));
                e.looks.set(data::CONTAINER_SIZE, Data::Int(16));
                e.looks.set(data::STRENGTH_MAX, Data::Int(5));
                e.looks.set(data::CONTAINER_STRENGTH, Data::Int(3));
                e.looks.set(data::MARK_VARIANT, Data::Int(if k.name == "llama" { 0 } else { 1 }));
            }
            "cat" => e.looks.set(data::VARIANT, Data::Int(1)),
            _ => {}
        }
        self.entities.all.insert(id, e);
        // the looks come right behind, so it's shown when they were read
        self.entities.changed.insert(id);
    }
    pub fn remove_entity(&mut self, s: &mut Session, id: i32) {
        let Some(e) = self.entities.all.remove(&id) else { return };
        self.entities.changed.remove(&id);
        if let Some(at) = e.frame {
            self.entities.frames.remove(&at);
            self.resend_block(s, at);
        } else if e.shown.is_some() {
            s.send(ids::RemoveEntity, Writer::new().var64(self.id(id) as i64));
        }
        if e.vehicle.is_some() {
            for v in self.entities.all.values_mut() {
                v.riders.retain(|r| *r != id);
            }
        }
        for r in e.riders {
            if let Some(r) = self.entities.all.get_mut(&r) {
                r.vehicle = None;
            }
            if r == self.me {
                self.stands_up(s);
            }
        }
    }
    /// The player goes to another dimension: nobody else is there any more.
    pub fn forget_entities(&mut self, s: &mut Session) {
        let ids: Vec<i32> = self.entities.all.keys().copied().filter(|i| *i != self.me).collect();
        ids.into_iter().for_each(|i| self.remove_entity(s, i));
    }
    /// After dying or in another dimension, nothing sticks to the player any more.
    pub fn reset_player(&mut self, s: &mut Session) {
        let me = self.id(self.me);
        for e in std::mem::take(&mut self.body.effects).into_keys() {
            s.send(ids::MobEffect, Writer::new().uvar64(me).u8(3).var(e).var(0).bool(false).var(0).uvar64(0).bool(false));
        }
        self.dig.stop();
        self.using = Default::default();
        self.create_self(s);
    }
    /// The player's own entity, which exists from the start.
    fn create_self(&mut self, s: &mut Session) {
        let kind = s.java.tables.kinds.iter().position(|k| k.name == "player").unwrap_or(0);
        let looks = s.java.tables.kinds.get(kind).map(first_looks).unwrap_or_default();
        let shown = Some(Looks::default());
        let e = Entity { kind: kind as i32, scale: 1.0, grown: 1.0, looks, shown, ..Entity::default() };
        self.entities.all.insert(self.me, e);
        self.entities.changed.insert(self.me);
    }

    fn move_entity(&mut self, s: &mut Session, id: i32, how: impl FnOnce(&mut Entity)) {
        let Some(e) = self.entities.all.get_mut(&id) else { return };
        how(e);
        // riders go where their vehicle goes
        if e.shown.is_none() || e.frame.is_some() || id == self.me {
            return;
        }
        let Some(k) = s.java.tables.kinds.get(e.kind as usize) else { return };
        let (yaw, head) = e.direction(k);
        let mut w = Writer::new();
        w.uvar64(id as u32 as u64 + 1).u8(e.on_ground as u8).vec3(e.place(k)).u8(turn(e.pitch)).u8(turn(yaw)).u8(turn(head));
        if k.name == "player" {
            w = Writer::new();
            w.uvar64(id as u32 as u64 + 1).vec3(e.place(k)).vec3([e.pitch, yaw, head]).u8(0).bool(e.on_ground).uvar64(0).bool(false).uvar64(0);
            return s.send(ids::MovePlayer, &w);
        }
        s.send(ids::MoveEntityAbsolute, &w);
    }
    fn entity_data(&mut self, s: &mut Session, id: i32, list: Vec<(u8, looks::Value)>) {
        let java = s.java.clone();
        let Some(mut e) = self.entities.all.remove(&id) else { return };
        let find = |u: u128| {
            if s.uuid == Some(u) { Some(self.id(self.me)) } else { self.entities.all.iter().find(|x| x.1.uuid == u).map(|x| self.id(*x.0)) }
        };
        let around = Around { java: &java, game: &self.data, me: self.me, find: &find };
        let mut again = false;
        let mut hearts = None;
        for (i, v) in &list {
            again |= looks::apply(&mut e, &around, *i, v);
            let meaning = e.kind(&java).and_then(|k| k.data.get(*i as usize));
            if let (looks::Value::Number(n), Some("absorption_hearts")) = (v, meaning.map(|m| m.as_str())) {
                hearts = Some(*n as f32);
            }
        }
        if let Some(n) = hearts.filter(|_| id == self.me) {
            self.body.absorption = n;
            self.send_attributes(s);
        }
        if again && e.shown.is_some() && id != self.me {
            if e.frame.is_none() {
                s.send(ids::RemoveEntity, Writer::new().var64(self.id(id) as i64));
            }
            e.shown = None;
        }
        self.entities.all.insert(id, e);
        self.entities.changed.insert(id);
    }

    /// Tells the client about everything that changed, once all packets that belong together are read.
    pub fn entity_tick(&mut self, s: &mut Session) {
        if !self.spawned && !self.initialized {
            return;
        }
        let list = std::mem::take(&mut self.entities.changed);
        for id in list {
            self.show_entity(s, id);
        }
    }
    fn show_entity(&mut self, s: &mut Session, id: i32) {
        let java = s.java.clone();
        let Some(mut e) = self.entities.all.remove(&id) else { return };
        let Some(k) = e.kind(&java) else { return };
        e.looks.set(data::SCALE, Data::Float(e.scale * e.grown));
        if k.is_living() && e.health <= 0.0 && !e.looks.has(flag::NO_AI) {
            e.looks.flag(flag::HAS_COLLISION, false);
        }
        let my = self.id(id);
        if matches!(k.name.as_str(), "item_frame" | "glow_item_frame") {
            self.show_frame(s, id, &mut e, k);
        } else if let Some(shown) = &e.shown {
            let mut now = e.looks.clone();
            if id == self.me {
                // the client knows better what it does
                for f in [flag::SNEAKING, flag::SPRINTING, flag::SWIMMING, flag::CRAWLING] {
                    now.flag(f, self.input.does(f));
                }
                let (w, h) = self.input.size();
                now.set(data::WIDTH, Data::Float(w));
                now.set(data::HEIGHT, Data::Float(h));
            }
            let changes = now.changes(Some(shown));
            if !changes.is_empty() {
                let mut w = Writer::new();
                w.uvar64(my);
                looks::write(&mut w, &changes);
                s.send(ids::SetEntityData, w.uvar(0).uvar(0).uvar64(0));
            }
            e.shown = Some(now);
            if std::mem::take(&mut e.dressed) && id != self.me {
                self.dress(s, my, &e.equipment, k);
            }
        } else if self.spawn_entity(s, id, &e, k) {
            e.shown = Some(e.looks.clone());
            if std::mem::take(&mut e.dressed) && k.is_living() {
                self.dress(s, my, &e.equipment, k);
            }
        }
        self.entities.all.insert(id, e);
    }
    /// Sends the packet that makes it appear. False if it can't be shown yet or not at all.
    fn spawn_entity(&mut self, s: &mut Session, id: i32, e: &Entity, k: &Kind) -> bool {
        let my = self.id(id);
        let speed = e.speed.map(|c| c as f32);
        let mut w = Writer::new();
        let (yaw, head) = e.direction(k);
        match k.name.as_str() {
            "" | "marker" => return false,
            "item" => {
                if e.item.is_empty() {
                    return false;
                }
                let shown = self.data.show(&s.java, &e.item);
                w.var64(my as i64).uvar64(my);
                self.data.write_item(&mut w, &shown, 1);
                w.vec3(e.place(k)).vec3(speed);
                looks::write(&mut w, &e.looks.changes(None));
                s.send(ids::AddItemEntity, w.bool(false));
                return true;
            }
            "painting" => {
                let Some(name) = s.java.paintings.get(e.item.id as usize) else { return false };
                let (motif, wide, high) = painting(name);
                // Java's direction is a face, Bedrock's starts at south
                let direction = match e.direction {
                    2 => 2,
                    4 => 1,
                    5 => 3,
                    _ => 0,
                };
                // Java sends the block at the picture's middle, Bedrock wants the point in the middle
                let (side, side2) = if wide % 2 == 0 { (1.0, 0.0) } else { (0.5, 0.5) };
                let (near, far) = (1.0 / 32.0, 31.0 / 32.0);
                let (x, z) = match direction {
                    1 => (far, side),
                    2 => (side2, far),
                    3 => (near, side2),
                    _ => (side, near),
                };
                let up = if high % 2 == 0 { 1.0 } else { 0.5 };
                let at = e.pos.map(|c| c.floor() as f32);
                let at = [at[0] + x, at[1] + up, at[2] + z];
                w.var64(my as i64).uvar64(my).vec3(at).var(direction).str(&motif);
                s.send(ids::AddPainting, &w);
                return true;
            }
            "player" => {
                let Some(name) = self.player_name(e.uuid) else { return false };
                w.uuid(e.uuid).str(&name).uvar64(my).str("").vec3([e.pos[0] as f32, e.pos[1] as f32, e.pos[2] as f32]).vec3(speed);
                w.vec3([e.pitch, yaw, head]);
                let hand = self.data.show(&s.java, &e.equipment[0]);
                self.data.write_item(&mut w, &hand, 1);
                w.var(self.player_mode(e.uuid));
                looks::write(&mut w, &e.looks.changes(None));
                w.uvar(0).uvar(0);
                // abilities: an ordinary member that can do what everyone can do
                w.i64(my as i64).u8(1).u8(0).uvar(1).u16(1).u32(0x7FFFF).u32(0b111111).f32(0.05).f32(1.0).f32(0.1);
                w.uvar(0);
                if s.protocol >= versions::V26_60 {
                    w.bool(false);
                }
                w.str("").i32(-1);
                self.before_spawn(s, e.uuid);
                s.send(ids::AddPlayer, &w);
                self.after_spawn(s, e.uuid);
                return true;
            }
            _ => {}
        }
        if k.bedrock.is_empty() {
            return false;
        }
        w.var64(my as i64).uvar64(my).str(&format!("minecraft:{}", k.bedrock)).vec3(e.place(k)).vec3(speed);
        w.vec2([e.pitch, yaw]).f32(head).f32(yaw).uvar(0);
        looks::write(&mut w, &e.looks.changes(None));
        w.uvar(0).uvar(0).uvar(0);
        if s.protocol >= versions::V26_60 {
            w.bool(false);
        }
        s.send(ids::AddEntity, &w);
        true
    }
    fn dress(&self, s: &mut Session, my: u64, items: &[Stack; 8], k: &Kind) {
        let java = s.java.clone();
        let show = |i: usize| self.data.show(&java, &items[i]);
        let mut w = Writer::new();
        w.uvar64(my);
        for i in [5, 4, 3, 2, 6] {
            self.data.write_item(&mut w, &show(i), 1);
        }
        s.send(ids::MobArmorEquipment, &w);
        // a horse has no hands, but some of what Java puts there is shown
        if k.name.contains("horse") {
            return;
        }
        for (hand, container) in [(0, 0), (1, 119)] {
            let mut w = Writer::new();
            w.uvar64(my);
            self.data.write_item(&mut w, &show(hand), 1);
            s.send(ids::MobEquipment, w.u8(0).u8(0).u8(container));
        }
    }

    // ---- pictures ----

    fn show_frame(&mut self, s: &mut Session, id: i32, e: &mut Entity, k: &Kind) {
        let at = e.pos.map(|c| c.floor() as i32);
        let glow = k.name == "glow_item_frame";
        let Some(block) = self.data.frames[glow as usize].get(e.direction as usize).copied() else { return };
        e.frame = Some(at);
        e.shown = Some(e.looks.clone());
        self.entities.frames.insert(at, id);
        if !self.chunks.contains_key(&(at[0] >> 4, at[2] >> 4)) {
            return;
        }
        self.update_block(s, at, block, 0);
        let mut t = Tag::map().with("x", at[0]).with("y", at[1]).with("z", at[2]).with("isMovable", 1i8);
        t.set("id", if glow { "GlowItemFrame" } else { "ItemFrame" });
        let shown = self.data.show(&s.java, &Stack { count: 1, ..e.item.clone() });
        if e.item.id > 0 {
            let name = self.data.name_of(shown.id).unwrap_or("stone");
            let mut i = Tag::map().with("Name", format!("minecraft:{name}")).with("Count", 1i8).with("Damage", shown.data as i16);
            if let Some(nbt) = shown.nbt {
                i.set("tag", nbt);
            }
            t.set("Item", i);
            t.set("ItemDropChance", 1.0f32);
            t.set("ItemRotation", (e.item.count - 1).max(0) as f32 * 45.0);
        }
        let mut w = Writer::new();
        t.write_network(w.block(at));
        s.send(ids::BlockEntityData, &w);
    }
    /// The entity that is a block in Bedrock, by its place.
    pub fn frame_at(&self, pos: [i32; 3]) -> Option<i32> {
        self.entities.frames.get(&pos).copied()
    }
    /// A chunk came: pictures in it have to be drawn on top.
    pub fn pictures_in(&mut self, _s: &mut Session, x: i32, z: i32) {
        let list = self.entities.frames.iter().filter(|(p, _)| (p[0] >> 4, p[2] >> 4) == (x, z)).map(|(_, id)| *id);
        self.entities.changed.extend(list);
    }
    pub fn block_changed(&mut self, pos: [i32; 3]) {
        if let Some(id) = self.frame_at(pos) {
            self.entities.changed.insert(id);
        }
    }

    // ---- riding ----

    fn passengers(&mut self, s: &mut Session, id: i32, now: Vec<i32>) {
        let java = s.java.clone();
        self.show_entity(s, id);
        let Some(v) = self.entities.all.get_mut(&id) else { return };
        let old = std::mem::replace(&mut v.riders, now.clone());
        let (vk, baby, height) = (v.kind, v.looks.has(flag::BABY), v.looks.data.get(&data::HEIGHT).cloned());
        let Some(vk) = java.tables.kinds.get(vk as usize) else { return };
        let height = if let Some(Data::Float(h)) = height { h } else { vk.height };
        let link = |s: &mut Session, rider: u64, kind: u8| {
            let vehicle = id as u32 as u64 + 1;
            s.send(ids::SetEntityLink, Writer::new().var64(vehicle as i64).var64(rider as i64).u8(kind).bool(false).bool(false).f32(0.0));
        };
        for r in old.iter().filter(|r| !now.contains(r)) {
            link(s, self.id(*r), 0);
            if let Some(e) = self.entities.all.get_mut(r) {
                e.vehicle = None;
                e.looks.flag(flag::RIDING, false);
                e.looks.set(data::SEAT, Data::Place([0.0; 3]));
                self.entities.changed.insert(*r);
            }
            if *r == self.me {
                self.stands_up(s);
            }
        }
        for (i, r) in now.iter().enumerate() {
            self.show_entity(s, *r);
            let Some(e) = self.entities.all.get_mut(r) else { continue };
            let Some(k) = java.tables.kinds.get(e.kind as usize) else { continue };
            e.vehicle = Some(id);
            let y = seat(vk, baby, height) + sits(k, e.looks.has(flag::BABY));
            let (x, z) = match vk.name.as_str() {
                n if vk.is_boat() && n.contains("chest") => (0.15, 0.0),
                _ if vk.is_boat() && now.len() > 1 => (if i == 0 { 0.2 } else { -0.6 }, 0.0),
                "camel" | "camel_husk" => (0.0, if i == 0 { 0.5 } else { -0.7 }),
                "chicken" => (0.0, -0.1),
                "llama" | "trader_llama" => (0.0, -0.3),
                "happy_ghast" => [(0.0, 1.7), (-1.7, 0.0), (0.0, -1.7), (1.7, 0.0)][i % 4],
                _ => (0.0, 0.0),
            };
            e.looks.flag(flag::RIDING, true);
            e.looks.set(data::SEAT, Data::Place([x, y, z]));
            self.show_entity(s, *r);
            link(s, self.id(*r), if i == 0 { 1 } else { 2 });
            if *r == self.me {
                self.input.riding = true;
            }
        }
    }
    fn stands_up(&mut self, _s: &mut Session) {
        self.input.riding = false;
    }
    /// What the player rides, with its kind.
    pub fn vehicle<'a>(&self, java: &'a Java) -> Option<(i32, &'a Kind)> {
        let id = self.entities.all.get(&self.me)?.vehicle?;
        Some((id, self.entities.all.get(&id)?.kind(java)?))
    }

    // ---- things that happen to them ----

    /// 1 swings the arm, 3 wakes up, 4 and 5 are hard hits.
    pub fn animate(&self, s: &mut Session, id: i32, what: u8, data: f32, hand: u8) {
        let mut w = Writer::new();
        w.u8(what).uvar64(self.id(id)).f32(data).bool(false);
        if s.protocol >= versions::V26_60 {
            w.u8(hand);
        }
        s.send(ids::Animate, &w);
    }
    pub fn entity_event(&self, s: &mut Session, id: i32, what: u8, data: i32) {
        s.send(ids::EntityEvent, Writer::new().uvar64(self.id(id)).u8(what).var(data).bool(false));
    }
    fn java_event(&mut self, s: &mut Session, id: i32, what: u8) {
        let java = s.java.clone();
        let Some(e) = self.entities.all.get(&id) else { return };
        let pos = e.pos;
        let kind = e.kind(&java).map_or("", |k| &k.name);
        let event = match what {
            3 => match kind {
                "egg" | "snowball" => return self.puff(s, pos, if kind == "egg" { "egg" } else { "snowball" }),
                _ => 3,
            },
            4 if matches!(kind, "iron_golem" | "evoker_fangs" | "warden") => 4,
            6 => 6,
            7 => 7,
            8 => 8,
            9 if id == self.me => {
                self.using = Default::default();
                9
            }
            9 => 9,
            10 if kind == "sheep" => 10,
            10 if kind == "tnt_minecart" => 31,
            11 => 19,
            34 => 20,
            12 => 21,
            13 => 22,
            14 => 23,
            15 => 24,
            16 => 16,
            17 => 25,
            18 => 26,
            20 | 60 => 61,
            21 => 28,
            24..=28 if id == self.me => {
                // the operator level says which commands and blocks are allowed
                self.players.level = what as i32 - 24;
                return self.send_abilities(s);
            }
            31 => 13,
            35 => {
                self.play(s, "random.totem", pos, 1.0, 1.0);
                65
            }
            45 => 29,
            47..=52 => return self.play(s, "random.break", pos, 1.0, 1.0),
            56 => 79,
            58 | 59 if kind == "goat" => 4,
            61 => 77,
            _ => return,
        };
        self.entity_event(s, id, event, 0);
    }

    // ---- the player's own condition ----

    pub fn send_attributes(&self, s: &mut Session) {
        let b = &self.body;
        let mut w = Writer::new();
        w.uvar64(self.id(self.me)).uvar(8);
        attribute(&mut w, "minecraft:health", 0.0, b.max_health.max(1.0), b.health.ceil().clamp(0.0, b.max_health.max(1.0)), 20.0);
        attribute(&mut w, "minecraft:absorption", 0.0, b.absorption.max(16.0), b.absorption.ceil(), 0.0);
        attribute(&mut w, "minecraft:movement", 0.0, 1024.0, b.speed, 0.1);
        attribute(&mut w, "minecraft:player.hunger", 0.0, 20.0, b.food as f32, 20.0);
        attribute(&mut w, "minecraft:player.saturation", 0.0, 20.0, b.saturation, 20.0);
        attribute(&mut w, "minecraft:player.level", 0.0, 24791.0, b.level as f32, 0.0);
        attribute(&mut w, "minecraft:player.experience", 0.0, 1.0, b.progress.clamp(0.0, 1.0), 0.0);
        attribute(&mut w, "minecraft:player.exhaustion", 0.0, 20.0, 0.0, 0.0);
        s.send(ids::UpdateAttributes, w.uvar64(0));
    }
    pub fn condition(&mut self, s: &mut Session, name: &str, r: &mut JavaReader) -> Result<(), Bad> {
        match name {
            "set_health" => {
                let (health, food, saturation) = (r.f32()?, r.varint()?, r.f32()?);
                if self.body.health <= 0.0 && health > 0.0 {
                    s.send(ids::Respawn, Writer::new().vec3(self.view()).u8(1).uvar64(0));
                }
                (self.body.health, self.body.food, self.body.saturation) = (health, food, saturation);
                self.send_attributes(s);
            }
            "set_experience" => {
                (self.body.progress, self.body.level) = (r.f32()?, r.varint()?);
                self.send_attributes(s);
            }
            "update_attributes" => {
                let id = r.varint()?;
                let java = s.java.clone();
                let mut new = vec![];
                for _ in 0..r.count(10)? {
                    let kind = r.varint()?;
                    let base = r.f64()?;
                    let mut list = vec![];
                    for _ in 0..r.count(10)? {
                        r.str()?;
                        list.push((r.f64()?, r.varint()?));
                    }
                    // Java adds the first kind, then multiplies with the sum of the second, then with each of the third
                    let sum = |op: i32| list.iter().filter(|m| m.1 == op).map(|m| m.0).sum::<f64>();
                    let start = base + sum(0);
                    let value = list.iter().filter(|m| m.1 == 2).fold(start + start * sum(1), |v, m| v * (1.0 + m.0));
                    new.push((Java::name(&java.attributes, kind), value as f32, base as f32));
                }
                if let Some((_, scale, _)) = new.iter().find(|a| a.0 == "scale") {
                    if let Some(e) = self.entities.all.get_mut(&id) {
                        e.grown = scale.clamp(0.0625, 16.0);
                        self.entities.changed.insert(id);
                    }
                }
                if id != self.me {
                    return self.others_health(s, id, &new);
                }
                for (name, value, _) in new {
                    match name {
                        "max_health" => self.body.max_health = value,
                        "movement_speed" => self.body.speed = value,
                        "attack_speed" => self.body.attack_speed = value,
                        _ => {}
                    }
                }
                self.send_attributes(s);
            }
            "update_mob_effect" => {
                let (id, kind, level, time, flags) = (r.varint()?, r.varint()?, r.varint()?, r.varint()?, r.u8()?);
                let kind = effect(Java::name(&s.java.effects, kind));
                if kind == 0 || !self.entities.all.contains_key(&id) {
                    return Ok(());
                }
                let old = if id == self.me { self.body.effects.insert(kind, level) } else { None };
                let mut w = Writer::new();
                w.uvar64(self.id(id)).u8(if old.is_some() { 2 } else { 1 }).var(kind).var(level).bool(flags & 2 != 0).var(time);
                s.send(ids::MobEffect, w.uvar64(0).bool(flags & 1 != 0));
            }
            _ => {
                let (id, kind) = (r.varint()?, r.varint()?);
                let kind = effect(Java::name(&s.java.effects, kind));
                if kind == 0 {
                    return Ok(());
                }
                if id == self.me {
                    self.body.effects.remove(&kind);
                }
                s.send(ids::MobEffect, Writer::new().uvar64(self.id(id)).u8(3).var(kind).var(0).bool(false).var(0).uvar64(0).bool(false));
            }
        }
        Ok(())
    }
    /// Horses show their health to the one who rides them.
    fn others_health(&mut self, s: &mut Session, id: i32, new: &[(&str, f32, f32)]) -> Result<(), Bad> {
        let Some(e) = self.entities.all.get(&id).filter(|e| e.shown.is_some()) else { return Ok(()) };
        let mut w = Writer::new();
        let mut list = vec![];
        for (name, value, _) in new {
            match *name {
                "max_health" => list.push(("minecraft:health", *value, e.health.ceil().clamp(0.0, *value))),
                "movement_speed" => list.push(("minecraft:movement", 1024.0, *value)),
                "jump_strength" => list.push(("minecraft:horse.jump_strength", 1024.0, *value)),
                _ => {}
            }
        }
        w.uvar64(self.id(id)).list(list.iter(), |w, (n, max, now)| attribute(w, n, 0.0, *max, *now, *now));
        if !list.is_empty() {
            s.send(ids::UpdateAttributes, w.uvar64(0));
        }
        Ok(())
    }
    pub fn abilities(&mut self, s: &mut Session, r: &mut JavaReader) -> Result<(), Bad> {
        let (flags, fly, _walk) = (r.u8()?, r.f32()?, r.f32()?);
        let b = &mut self.body;
        (b.invulnerable, b.flying, b.may_fly, b.fly_speed) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0, fly);
        self.send_abilities(s);
        Ok(())
    }
    /// What the player may do.
    pub fn send_abilities(&self, s: &mut Session) {
        let b = &self.body;
        let (spectator, adventure) = (self.mode == 3, self.mode == 2);
        let operator = self.players.level >= 2;
        let mut on = 0u32;
        // in the order of their bits
        let list = [
            !spectator && !adventure,
            !spectator && !adventure,
            !spectator,
            !spectator,
            !spectator,
            !spectator,
            operator,
            false,
            b.invulnerable,
            b.flying || spectator,
            b.may_fly || spectator,
            self.mode == 1,
        ];
        list.iter().enumerate().for_each(|(i, v)| on |= (*v as u32) << i);
        on |= (spectator as u32) << 17;
        let mut w = Writer::new();
        w.i64(self.id(self.me) as i64).u8(if operator { 2 } else { 1 }).u8(operator as u8).uvar(1);
        // the base layer, with all abilities in it
        w.u16(1).u32((1 << 20) - 1).u32(on).f32(b.fly_speed).f32(1.0).f32(0.1);
        s.send(ids::UpdateAbilities, &w);
        let mut w = Writer::new();
        // nobody is protected from anybody, the world can be changed, name tags, jumping up a block by itself
        w.bool(false).bool(false).bool(spectator || adventure).bool(true).bool(true);
        s.send(ids::UpdateAdventureSettings, &w);
    }
    /// Something Bedrock has as an item.
    pub fn shown(&self, java: &Java, i: &Stack) -> Shown {
        self.data.show(java, i)
    }
    /// All players that are near, for tests and the log.
    pub fn near(&self) -> BTreeMap<i32, [f64; 3]> {
        self.entities.all.iter().filter(|e| e.1.shown.is_some()).map(|(i, e)| (*i, e.pos)).collect()
    }
    /// Sneaking makes a player get off.
    pub fn get_off(&mut self, s: &mut Session) {
        for keys in [32, 0] {
            s.to_java("player_input", JavaWriter::new().u8(keys));
        }
    }
}
/// Bedrock's name for a painting, and its size in blocks.
fn painting(name: &str) -> (String, i32, i32) {
    const SIZES: [(&str, i32, i32); 40] = [
        ("wanderer", 1, 2),
        ("graham", 1, 2),
        ("prairie_ride", 1, 2),
        ("pool", 2, 1),
        ("courbet", 2, 1),
        ("sunset", 2, 1),
        ("sea", 2, 1),
        ("creebet", 2, 1),
        ("match", 2, 2),
        ("bust", 2, 2),
        ("stage", 2, 2),
        ("void", 2, 2),
        ("skull_and_roses", 2, 2),
        ("wither", 2, 2),
        ("earth", 2, 2),
        ("wind", 2, 2),
        ("water", 2, 2),
        ("fire", 2, 2),
        ("baroque", 2, 2),
        ("humble", 2, 2),
        ("fighters", 4, 2),
        ("changing", 4, 2),
        ("finding", 4, 2),
        ("lowmist", 4, 2),
        ("passage", 4, 2),
        ("skeleton", 4, 3),
        ("donkey_kong", 4, 3),
        ("pointer", 4, 4),
        ("pigscene", 4, 4),
        ("burning_skull", 4, 4),
        ("unpacked", 4, 4),
        ("orb", 4, 4),
        ("backyard", 3, 4),
        ("pond", 3, 4),
        ("bouquet", 3, 3),
        ("cavebird", 3, 3),
        ("cotan", 3, 3),
        ("endboss", 3, 3),
        ("fern", 3, 3),
        ("owlemons", 3, 3),
    ];
    let (w, h) = match name {
        "sunflowers" | "tides" | "dennis" => (3, 3),
        n => SIZES.iter().find(|p| p.0 == n).map_or((1, 1), |p| (p.1, p.2)),
    };
    // the newer ones, from "meditative" on, are written like in Java
    let new = ["meditative", "prairie_ride", "baroque", "humble", "unpacked", "backyard", "bouquet", "cavebird", "changing", "cotan"];
    let new2 = ["endboss", "fern", "finding", "lowmist", "orb", "owlemons", "passage", "pond", "sunflowers", "tides", "dennis"];
    if new.contains(&name) || new2.contains(&name) {
        return (name.into(), w, h);
    }
    let big = |w: &str| if w == "and" { "And".to_owned() } else { w[..1].to_uppercase() + &w[1..] };
    (name.split('_').filter(|w| !w.is_empty()).map(big).collect(), w, h)
}
const BUOYANCY: &str = r#"{"apply_gravity":true,"base_buoyancy":1.0,"big_wave_probability":0.02999999932944775,"big_wave_speed":10.0,"drag_down_on_buoyancy_removed":0.0,"liquid_blocks":["minecraft:water","minecraft:flowing_water"],"simulate_waves":false}"#;
