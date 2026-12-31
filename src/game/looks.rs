//! What entities look like and do: Java's numbered entries become Bedrock's flags and data.
use super::entities::Entity;
use crate::data::Bedrock;
use crate::io::{Bad, Writer};
use crate::items::Stack;
use crate::java::{Java, JavaReader};
use crate::nbt::Tag;
use std::collections::BTreeMap;

/// A value of Java's list.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(f64),
    Text(String),
    /// A position, or three numbers.
    Three([f32; 3]),
    Item(Stack),
    Uuid(u128),
    Nothing,
}
impl Value {
    fn int(&self) -> i32 {
        if let Self::Number(n) = self { *n as i32 } else { 0 }
    }
    fn yes(&self) -> bool {
        self.int() != 0
    }
}
/// How particles are described depends on the kind. Gives a color, if it has one.
pub fn particle_options(java: &Java, kind: i32, r: &mut JavaReader) -> Result<Option<i32>, Bad> {
    Ok(match Java::name(&java.particles, kind) {
        "block" | "block_marker" | "falling_dust" | "dust_pillar" | "block_crumble" => Some(r.varint()?),
        "dust" => (Some(r.i32()?), r.f32()?).0,
        "dust_color_transition" => (Some(r.i32()?), r.i32()?, r.f32()?).0,
        "entity_effect" | "tinted_leaves" | "flash" => Some(r.i32()?),
        "effect" | "instant_effect" => (Some(r.i32()?), r.f32()?).0,
        "dragon_breath" | "sculk_charge" => (None, r.f32()?).0,
        "item" => (None, Stack::read(java, r)?).0,
        "shriek" => (None, r.varint()?).0,
        "trail" => (None, r.vec3()?, r.i32()?, r.varint()?).0,
        "vibration" => {
            if r.varint()? == 0 {
                r.pos()?;
            } else {
                (r.varint()?, r.f32()?);
            }
            r.varint()?;
            None
        }
        _ => None,
    })
}
fn value(java: &Java, r: &mut JavaReader, kind: i32) -> Result<Value, Bad> {
    let opt = |r: &mut JavaReader, f: &dyn Fn(&mut JavaReader) -> Result<Value, Bad>| if r.bool()? { f(r) } else { Ok(Value::Nothing) };
    let pos = |r: &mut JavaReader| Ok(Value::Three(r.pos()?.map(|c| c as f32)));
    Ok(match kind {
        0 => Value::Number(r.i8()? as f64),
        2 => Value::Number(r.varlong()? as f64),
        3 => Value::Number(r.f32()? as f64),
        4 => Value::Text(r.str()?.into()),
        5 => Value::Text(java.read_text(r)?),
        6 => opt(r, &|r| java.read_text(r).map(Value::Text))?,
        7 => Value::Item(Stack::read(java, r)?),
        8 => Value::Number(r.bool()? as u8 as f64),
        9 | 39 => Value::Three([r.f32()?, r.f32()?, r.f32()?]),
        10 => pos(r)?,
        11 => opt(r, &pos)?,
        13 => opt(r, &|r| r.u128().map(Value::Uuid))?,
        16 => {
            let k = r.varint()?;
            particle_options(java, k, r)?;
            Value::Number(k as f64)
        }
        17 => {
            // the color of the first one, which is the only thing that Bedrock can show
            let mut color = Value::Nothing;
            for _ in 0..r.count(1)? {
                let k = r.varint()?;
                if let (Some(c), Value::Nothing) = (particle_options(java, k, r)?, &color) {
                    color = Value::Number(c as f64);
                }
            }
            color
        }
        // type and profession as one number each, and the level
        18 => Value::Three([r.varint()? as f32, r.varint()? as f32, r.varint()? as f32]),
        // the numbers of these start at 1, because 0 is "nothing"
        15 | 19 => match r.varint()? {
            0 => Value::Nothing,
            n => Value::Number(if kind == 15 { n as f64 } else { n as f64 - 1.0 }),
        },
        33 => opt(r, &|r| (r.str()?, r.pos()?).1.map(|_| Value::Nothing).first().cloned().ok_or(""))?,
        40 => {
            r.take(16)?;
            Value::Nothing
        }
        41 => return Err("a profile"),
        1 | 12 | 14 | 20..=43 => Value::Number(r.varint()? as f64),
        _ => return Err("an unknown kind of entity data"),
    })
}
/// Reads the list: the number of each entry, and what is in it. What comes after something unknown is lost.
pub fn read(java: &Java, r: &mut JavaReader) -> Vec<(u8, Value)> {
    let mut out = vec![];
    while let Ok(i) = r.u8() {
        if i == 255 {
            break;
        }
        let Ok(kind) = r.varint() else { break };
        match value(java, r, kind) {
            Ok(v) => out.push((i, v)),
            Err(_) => break,
        }
    }
    out
}

/// Data the way Bedrock wants it.
#[derive(Clone, Debug, PartialEq)]
pub enum Data {
    Byte(i8),
    Short(i16),
    Int(i32),
    Float(f32),
    Text(String),
    Tag(Tag),
    Block([i32; 3]),
    Long(i64),
    Place([f32; 3]),
}
macro_rules! constants {
    ($($name:ident = $n:literal)*) => { $(pub const $name: u32 = $n;)* };
}
/// The flags that are used here, by their bit.
pub mod flag {
    constants! {
        ON_FIRE = 0 SNEAKING = 1 RIDING = 2 SPRINTING = 3 USING_ITEM = 4 INVISIBLE = 5 SADDLED = 8 POWERED = 9 IGNITED = 10 BABY = 11
        CRITICAL = 13 SHOW_NAME = 14 ALWAYS_SHOW_NAME = 15 NO_AI = 16 SILENT = 17 WALL_CLIMBING = 18 CAN_CLIMB = 19 RESTING = 23
        SITTING = 24 ANGRY = 25 INTERESTED = 26 TAMED = 28 LEASHED = 30 SHEARED = 31 GLIDING = 32 BREATHING = 35 CHESTED = 36
        SHOW_BOTTOM = 38 STANDING = 39 SHAKING = 40 CASTING = 42 CHARGING = 43 WASD_CONTROLLED = 44 CAN_POWER_JUMP = 45
        HAS_COLLISION = 48 HAS_GRAVITY = 49 DANCING = 51 ENCHANTED = 52 TRANSFORMING = 55 SPIN_ATTACK = 56 SWIMMING = 57 BRIBED = 58
        PREGNANT = 59 LAYING_EGG = 60 EATING = 63 LAYING_DOWN = 64 SNEEZING = 65 TRUSTING = 66 ROLLING = 67 BLOCKING = 72
        SLEEPING = 76 HIDDEN_WHEN_INVISIBLE = 89 PLAYING_DEAD = 98 CROAKING = 101 EMERGING = 104
        DIGGING = 106 DASH_COOLDOWN = 108 SCENTING = 110 RISING = 111 HAPPY = 112 SEARCHING = 113 CRAWLING = 114 BODY_BLOCKED = 118
        COLLIDABLE = 121
    }
}
/// The entries that are used here.
pub mod data {
    constants! {
        FLAGS = 0 STRUCTURE = 1 VARIANT = 2 COLOR = 3 NAME = 4 OWNER = 5 TARGET = 6 AIR = 7 EFFECT_COLOR = 8
        HURT_TICKS = 11 HURT_DIRECTION = 12 HORSE_FLAGS = 16 FIREWORK = 16 DISPLAY_BLOCK = 16
        DISPLAY_OFFSET = 17 CUSTOM_DISPLAY = 18 CHARGE = 22 PLAYER_FLAGS = 26 BED = 28 LEASH_HOLDER = 37 SCALE = 38 AIR_MAX = 42
        MARK_VARIANT = 43 CONTAINER_KIND = 44 CONTAINER_SIZE = 45 CONTAINER_STRENGTH = 46 TARGET_BLOCK = 47 WITHER_TICKS = 48
        WITHER_TARGET = 49 WITHER_AERIAL = 52 WIDTH = 53 HEIGHT = 54 FUSE = 55 SEAT = 56 CLOUD_RADIUS = 61 CLOUD_WAITING = 62
        SHULKER_PEEK = 64 SHULKER_FACE = 65 STRENGTH = 75
        STRENGTH_MAX = 76 SPELL_COLOR = 77 ALWAYS_SHOW_NAME = 81 COLOR_2 = 82 PUFFED = 86 SITTING = 89 SITTING_BEFORE = 90
        EATING_COUNTER = 91 FLAGS_2 = 92 CLOUD_DURATION = 95 CLOUD_RATE = 97 CLOUD_ON_PICKUP = 98 TRADE_TIER = 101
        BUOYANT = 119 FREEZING = 120 BUOYANCY = 121 HEARTBEAT = 125
    }
}
/// How entities look: flags and data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Looks {
    pub flags: u128,
    pub data: BTreeMap<u32, Data>,
}
impl Looks {
    pub fn flag(&mut self, n: u32, on: bool) {
        if on { self.flags |= 1 << n } else { self.flags &= !(1 << n) }
    }
    pub fn has(&self, n: u32) -> bool {
        self.flags >> n & 1 == 1
    }
    pub fn set(&mut self, n: u32, v: Data) {
        self.data.insert(n, v);
    }
    /// Everything that is different from `old`, or everything.
    pub fn changes(&self, old: Option<&Self>) -> BTreeMap<u32, Data> {
        let mut out: BTreeMap<u32, Data> =
            self.data.iter().filter(|(k, v)| old.is_none_or(|o| o.data.get(k) != Some(v))).map(|(k, v)| (*k, v.clone())).collect();
        if old.is_none_or(|o| o.flags != self.flags) {
            out.insert(data::FLAGS, Data::Long(self.flags as i64));
            out.insert(data::FLAGS_2, Data::Long((self.flags >> 64) as i64));
        }
        out
    }
}
pub fn write(w: &mut Writer, list: &BTreeMap<u32, Data>) {
    w.list(list.iter(), |w, (k, v)| {
        // the kind twice: once to choose how it is written, once as a part of the data
        let mut kind = |n: u8| _ = w.uvar(*k).uvar(n as u32).u8(n);
        match v {
            Data::Byte(v) => (kind(0), w.i8(*v)).0,
            Data::Short(v) => (kind(1), w.i16(*v)).0,
            Data::Int(v) => (kind(2), w.var(*v)).0,
            Data::Float(v) => (kind(3), w.f32(*v)).0,
            Data::Text(v) => (kind(4), w.str(v)).0,
            Data::Tag(v) => (kind(5), v.write_network(w)).0,
            Data::Block(v) => (kind(6), w.block(*v)).0,
            Data::Long(v) => (kind(7), w.var64(*v)).0,
            Data::Place(v) => (kind(8), w.vec3(*v)).0,
        }
    });
}

/// How big somebody is in a pose, by Java's number of the pose.
pub fn size(width: f32, height: f32, player: bool, pose: i32) -> (f32, f32) {
    match pose {
        // gliding, swimming, spinning with a trident
        1 | 3 | 4 if player => (0.6, 0.6),
        5 if player => (0.6, 1.5),
        2 => (0.2, 0.2),
        _ => (width, height),
    }
}
/// What else an entry needs to know.
pub struct Around<'a> {
    pub java: &'a Java,
    pub game: &'a Bedrock,
    pub me: i32,
    /// Bedrock's number of the entity with a UUID.
    pub find: &'a dyn Fn(u128) -> Option<u64>,
}
fn villager(l: &mut Looks, v: &Value) {
    // Java's numbers of regions and professions to Bedrock's
    const REGIONS: [i32; 7] = [1, 2, 0, 3, 4, 5, 6];
    const PROFESSIONS: [i32; 15] = [0, 8, 11, 6, 7, 1, 2, 4, 12, 5, 13, 14, 3, 10, 9];
    let Value::Three([region, profession, level]) = v else { return };
    l.set(data::VARIANT, Data::Int(PROFESSIONS.get(*profession as usize).copied().unwrap_or(0)));
    l.set(data::MARK_VARIANT, Data::Int(REGIONS.get(*region as usize).copied().unwrap_or(0)));
    l.set(data::TRADE_TIER, Data::Int(*level as i32 - 1));
}
/// Bedrock's numbers of kinds of animals.
fn variant(java: &Java, kind: &str, n: i32) -> i32 {
    let base = if kind == "mooshroom" { "" } else { kind };
    let Some(name) = java.variants.get(base).and_then(|l| l.get(n as usize)) else { return n };
    let order: &[&str] = match kind {
        "cat" => &["white", "black", "red", "siamese", "british_shorthair", "calico", "persian", "ragdoll", "tabby", "all_black", "jellie"],
        "wolf" => &["pale", "ashen", "black", "chestnut", "rusty", "snowy", "spotted", "striped", "woods"],
        "frog" => &["temperate", "cold", "warm"],
        _ => &["temperate", "warm", "cold"],
    };
    order.iter().position(|o| o == name).unwrap_or(0) as i32
}

/// Takes one entry of Java's list over. Says if the entity has to be spawned again.
pub fn apply(e: &mut Entity, a: &Around, index: u8, v: &Value) -> bool {
    use flag as f;
    let Some(kind) = a.java.tables.kinds.get(e.kind as usize) else { return false };
    let Some(meaning) = kind.data.get(index as usize) else { return false };
    let bit = |n: i32| v.int() & n != 0;
    let target = |id: i32| if id <= 0 { 0 } else { id as i64 + 1 };
    let number = v.int();
    if let (Value::Item(i), "item" | "item_in_frame" | "firework_item") = (v, meaning.as_str()) {
        let new = e.item.id != i.id;
        e.item = i.clone();
        if meaning == "firework_item" {
            if let Some(nbt) = a.game.show(a.java, i).nbt {
                e.looks.set(data::FIREWORK, Data::Tag(nbt));
            }
        }
        // an item that lies around has to look like the new one, but its number may change
        return new || meaning == "item_in_frame";
    }
    if let Some(name) = meaning.strip_prefix("flag:") {
        let n = match name {
            "show_bottom" => f::SHOW_BOTTOM,
            "enchanted" => f::ENCHANTED,
            "powered" => f::POWERED,
            "trusting" => f::TRUSTING,
            "standing" => f::STANDING,
            "chested" => f::CHESTED,
            "interested" => f::INTERESTED,
            _ => return false,
        };
        e.looks.flag(n, v.yes());
        if n == f::CHESTED {
            e.looks.set(data::CONTAINER_KIND, Data::Byte(12));
            e.looks.set(data::CONTAINER_SIZE, Data::Int(if v.yes() { 16 } else { 1 }));
        }
        return false;
    }
    let l = &mut e.looks;
    match meaning.as_str() {
        "flags" => {
            l.flag(f::ON_FIRE, bit(1));
            l.flag(f::SNEAKING, bit(2));
            l.flag(f::SPRINTING, bit(8));
            e.invisible = bit(32);
            l.flag(f::INVISIBLE, bit(32) || e.hidden);
            l.flag(f::GLIDING, bit(128));
        }
        "air" => l.set(data::AIR, Data::Short(number.clamp(-20, 300) as i16)),
        "custom_name" => {
            e.name = if let Value::Text(t) = v { Some(t.clone()) } else { None };
            l.set(data::NAME, Data::Text(e.name.clone().unwrap_or_default()));
        }
        "custom_name_visible" => {
            l.set(data::ALWAYS_SHOW_NAME, Data::Byte(v.yes() as i8));
            l.flag(f::ALWAYS_SHOW_NAME, v.yes());
        }
        "silent" => l.flag(f::SILENT, v.yes()),
        "gravity" => l.flag(f::HAS_GRAVITY, !v.yes()),
        "pose" => {
            e.pose = number;
            l.flag(f::SLEEPING, number == 2);
            l.flag(f::SWIMMING, number == 3);
            // creatures of the deep: roaring, sniffing, coming out of the ground, digging, croaking
            l.flag(f::SITTING, number == 10 || l.has(f::SITTING) && kind.bedrock != "camel");
            l.flag(f::CROAKING, number == 8);
            l.flag(f::EMERGING, number == 13);
            l.flag(f::DIGGING, number == 14);
            let (w, h) = size(kind.width, kind.height, kind.name == "player", number);
            l.set(data::WIDTH, Data::Float(w));
            l.set(data::HEIGHT, Data::Float(h));
        }
        "freezing" => l.set(data::FREEZING, Data::Float((number as f32 / 140.0).clamp(0.0, 1.0))),
        "living_entity_flags" => {
            let shield = |s: &Stack| Java::name(&a.java.items, s.id) == "shield";
            let hand = if bit(2) { &e.equipment[1] } else { &e.equipment[0] };
            l.flag(f::BLOCKING, bit(1) && shield(hand));
            l.flag(f::USING_ITEM, bit(1) && !shield(hand));
            l.flag(f::SPIN_ATTACK, bit(4));
        }
        "health" => e.health = if let Value::Number(n) = v { *n as f32 } else { 0.0 },
        "particles" => l.set(data::EFFECT_COLOR, Data::Int(number)),
        "bed_position" => {
            e.bed = if let Value::Three(p) = v { Some(p.map(|c| c as i32)) } else { None };
            l.set(data::BED, Data::Block(e.bed.unwrap_or_default()));
            l.set(data::PLAYER_FLAGS, Data::Byte(if e.bed.is_some() { 2 } else { 0 }));
        }
        "mob_flags" => {
            l.flag(f::NO_AI, bit(1));
            if !matches!(kind.name.as_str(), "pillager" | "piglin") {
                l.flag(f::CHARGING, bit(4));
            }
        }
        "baby" | "zombie_baby" => {
            l.flag(f::BABY, v.yes());
            e.scale = if v.yes() { 0.55 } else { 1.0 };
        }
        // things that fly, lie around or ride
        "radius" => {
            let r = if let Value::Number(n) = v { (*n as f32).clamp(0.5, 32.0) } else { 0.5 };
            l.set(data::CLOUD_RADIUS, Data::Float(r));
            l.set(data::WIDTH, Data::Float(2.0 * r));
        }
        "arrow_flags" => l.flag(f::CRITICAL, bit(1)),
        "fuse_length" => {
            l.flag(f::IGNITED, true);
            l.set(data::FUSE, Data::Int(number));
        }
        "hooked_entity" => l.set(data::TARGET, Data::Long(target(number - 1))),
        "custom_block" => {
            l.set(data::CUSTOM_DISPLAY, Data::Byte((number != 0) as i8));
            l.set(data::DISPLAY_BLOCK, Data::Int(a.game.block(number) as i32));
        }
        "custom_block_offset" => l.set(data::DISPLAY_OFFSET, Data::Int(number)),
        "data:structural_integrity" => l.set(data::STRUCTURE, Data::Int(number)),
        "data:hurt_direction" => l.set(data::HURT_DIRECTION, Data::Int(number)),
        "data:hurt_ticks" => l.set(data::HURT_TICKS, Data::Int(number)),
        "block_target" => match v {
            Value::Three(p) => l.set(data::TARGET_BLOCK, Data::Block(p.map(|c| c as i32))),
            _ => _ = l.data.remove(&data::TARGET_BLOCK),
        },
        "painting_type" => {
            e.item.id = number;
            return true;
        }
        "direction_metadata" => {
            e.direction = number;
            return true;
        }
        "item_rotation" => {
            e.item.count = number.clamp(0, 7) + 1;
            return true;
        }
        "armor_stand_flags" => {
            l.flag(f::BABY, bit(1));
            e.scale = if bit(1) { 0.55 } else { 1.0 };
            if bit(16) {
                l.set(data::WIDTH, Data::Float(0.0));
                l.set(data::HEIGHT, Data::Float(0.0));
            }
        }
        "text_metadata" => {
            // several lines at one place
            let Value::Text(t) = v else { return false };
            e.name = Some(t.clone());
            l.set(data::NAME, Data::Text(t.clone()));
        }
        // creatures
        "dancing" => l.flag(f::DANCING, v.yes()),
        "bat_flags" => l.flag(f::RESTING, bit(1)),
        "sheared" => l.flag(f::SHEARED, v.yes()),
        "blaze_flags" => l.flag(f::ON_FIRE, bit(1)),
        "can_move" => l.flag(f::BODY_BLOCKED, !v.yes()),
        "swelling" => l.flag(f::IGNITED, number == 1),
        "ignited" if v.yes() => l.flag(f::IGNITED, true),
        "carried_block" => {
            let block = a.java.state(number).map_or(0, |s| a.java.item(&s.name));
            e.equipment[0] = Stack::new(block, (block != 0) as i32);
            e.dressed = true;
        }
        "angry" => l.flag(f::ANGRY, v.yes()),
        "ghast_attacking" => l.set(data::CHARGE, Data::Byte(v.yes() as i8)),
        "phantom_scale" => e.scale = 1.0 + 0.15 * number as f32,
        "attached_face" => l.set(data::SHULKER_FACE, Data::Byte(number as i8)),
        "shulker_height" => l.set(data::SHULKER_PEEK, Data::Int(number)),
        "shulker_color" => l.set(data::VARIANT, Data::Int(if number == 16 { 16 } else { (number - 15).abs() })),
        "converting_to_stray" | "converting_to_drowned" => l.flag(f::SHAKING, v.yes()),
        "transforming" => {
            l.flag(f::TRANSFORMING, v.yes());
            l.flag(f::SHAKING, v.yes());
        }
        "snow_golem_flags" => l.flag(f::SHEARED, !bit(16)),
        "spider_flags" => l.flag(f::WALL_CLIMBING, bit(1)),
        "vex_flags" => l.set(data::TARGET, Data::Long(if bit(1) { target(a.me) } else { 0 })),
        "anger_level" => l.set(data::HEARTBEAT, Data::Int(40 - ((number as f32 / 80.0).clamp(0.0, 1.0) * 30.0) as i32)),
        "target1" | "target2" | "target3" => {
            l.set(data::WITHER_TARGET + (meaning.as_bytes()[6] - b'1') as u32, Data::Long(target(number)));
        }
        "invulnerable_ticks" => {
            l.set(data::WITHER_TICKS, Data::Int(number));
            l.set(data::WITHER_AERIAL, Data::Short((number < 165) as i16));
        }
        "villager_data" | "zombie_villager_data" => villager(l, v),
        "guardian_target" => l.set(data::TARGET, Data::Long(target(number))),
        "tongue_target" => l.set(data::TARGET, Data::Long(if *v == Value::Nothing { 0 } else { target(number) })),
        "pufferfish_size" => {
            l.set(data::PUFFED, Data::Byte(number as i8));
            l.set(data::VARIANT, Data::Int(number));
        }
        "fish_variant" => {
            l.set(data::VARIANT, Data::Int((number & 255).min(1)));
            l.set(data::MARK_VARIANT, Data::Int((number >> 8 & 255).min(5)));
            l.set(data::COLOR, Data::Byte((number >> 16 & 15) as i8));
            l.set(data::COLOR_2, Data::Byte((number >> 24 & 15) as i8));
        }
        "charging_crossbow" => {
            l.flag(f::CHARGING, v.yes());
            l.set(data::CHARGE, Data::Byte(if v.yes() { 64 } else { 0 }));
        }
        "spell_type" => {
            l.flag(f::CASTING, (1..4).contains(&number));
            let color = [0, 0xFFB3B3CC, 0xFF664D59, 0xFFB38033u32].get(number as usize).copied().unwrap_or(0);
            l.set(data::SPELL_COLOR, Data::Int(color as i32));
        }
        "playing_dead" => l.flag(f::PLAYING_DEAD, v.yes()),
        "variant" | "data:variant" | "mooshroom_variant" | "fox_variant" | "rabbit_variant" => {
            let n = match kind.name.as_str() {
                // Bedrock has two of them the other way round
                "axolotl" => [0, 3, 2, 1].get(number as usize).copied().unwrap_or(number),
                "rabbit" => {
                    l.flag(f::BRIBED, number == 99);
                    if number == 99 { 1 } else { number }
                }
                k => variant(a.java, k, number),
            };
            l.set(data::VARIANT, Data::Int(n));
        }
        "bee_flags" => {
            e.stung = bit(4);
            l.set(data::MARK_VARIANT, Data::Int(bit(4) as i32));
        }
        "anger_time" => l.flag(f::ANGRY, number > 0),
        "fox_flags" => {
            for (b, n) in [(1, f::SITTING), (4, f::SNEAKING), (8, f::INTERESTED), (32, f::SLEEPING)] {
                l.flag(n, bit(b));
            }
        }
        "eating_counter" => {
            l.flag(f::EATING, number > 0);
            l.set(data::EATING_COUNTER, Data::Int(number));
        }
        "main_gene" | "hidden_gene" => {
            e.genes[(meaning == "hidden_gene") as usize] = number;
            let [main, hidden] = e.genes;
            // brown and weak only show if both genes are the same
            l.set(data::VARIANT, Data::Int(if matches!(main, 4 | 5) && main != hidden { 0 } else { main }));
        }
        "panda_flags" => {
            for (b, n) in [(2, f::SNEEZING), (4, f::ROLLING), (8, f::SITTING), (16, f::LAYING_DOWN)] {
                l.flag(n, bit(b));
            }
            for k in [data::SITTING, data::SITTING_BEFORE] {
                l.set(k, Data::Float(bit(8) as u8 as f32));
            }
        }
        "sheep_flags" => {
            l.flag(f::SHEARED, bit(16));
            l.set(data::COLOR, Data::Byte((number & 15) as i8));
        }
        "sniffer_state" => {
            for (n, state) in [(f::HAPPY, 1), (f::SCENTING, 2), (f::SEARCHING, 4), (f::DIGGING, 5), (f::RISING, 6)] {
                l.flag(n, number == state);
            }
        }
        "pregnant" => l.flag(f::PREGNANT, v.yes()),
        "laying_egg" => l.flag(f::LAYING_EGG, v.yes()),
        "cube_scale" => {
            e.scale = 0.1 + number as f32;
            l.set(data::VARIANT, Data::Int(number));
        }
        "horse_flags" => {
            l.flag(f::TAMED, bit(2));
            l.flag(f::EATING, bit(16));
            l.flag(f::STANDING, bit(32));
            let mouth = if bit(64) {
                0x80
            } else if bit(16) {
                0x20
            } else {
                0
            };
            l.set(data::HORSE_FLAGS, Data::Long(mouth));
        }
        "horse_variant" => {
            l.set(data::VARIANT, Data::Int(number & 255));
            l.set(data::MARK_VARIANT, Data::Int((number >> 8) % 5));
        }
        "strength" => l.set(data::STRENGTH, Data::Int(number.clamp(1, 5))),
        "dashing" => l.flag(f::DASH_COOLDOWN, v.yes()),
        "tameable_flags" => {
            l.flag(f::SITTING, bit(1));
            l.flag(f::ANGRY, bit(2));
            l.flag(f::TAMED, bit(4));
            if bit(4) {
                l.set(data::COLOR, Data::Byte(e.collar));
            }
        }
        "owner" => {
            let id = if let Value::Uuid(u) = v { (a.find)(*u).map_or(i64::MAX, |id| id as i64) } else { 0 };
            l.set(data::OWNER, Data::Long(id));
        }
        "resting" => l.flag(f::RESTING, v.yes()),
        "collar_color" => {
            e.collar = number as i8;
            if l.has(f::TAMED) {
                l.set(data::COLOR, Data::Byte(e.collar));
            }
        }
        _ => {}
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_is_written_with_its_kind() {
        let mut a = Looks::default();
        a.flag(flag::CRAWLING, true);
        a.set(data::AIR, Data::Short(-1));
        let b = a.clone();
        a.flag(flag::ON_FIRE, true);
        assert_eq!(a.changes(Some(&b)).len(), 2);
        let mut w = Writer::new();
        write(&mut w, &a.changes(None));
        // flags, air, more flags: bit 114 is bit 50 of the second number
        let mut want = Writer::new();
        want.uvar(3).uvar(0).uvar(7).u8(7).var64(1).uvar(7).uvar(1).u8(1).i16(-1).uvar(92).uvar(7).u8(7).var64(1 << 50);
        assert_eq!(w, want);
    }
}
