//! Items: how Java packets describe them, and what Bedrock should show for them.
use crate::data::Bedrock;
use crate::io::{Bad, Writer};
use crate::java::{Java, JavaReader, JavaWriter};
use crate::nbt::Tag;

/// Some items of one kind.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stack {
    pub id: i32,
    pub count: i32,
    /// What differs from other items of the kind: number, bytes, and the same readable.
    pub parts: Vec<(i32, Vec<u8>, Tag)>,
    pub removed: Vec<i32>,
}

/// The layout of all item components, in a small language: `v` number in few bytes, `i` 4 bytes, `f` `d` with a decimal point,
/// `b` yes or no, `s` text, `n` NBT, `p` position, `u` UUID, `h` a registry's entry + 1, `I` an item, `J` maybe an item, `.` nothing,
/// `[x]` a list, `<xy>` pairs, `?x` maybe, `{name:x,…}` several, `t` a number and NBT, `P` a player's profile, `D` how to show a modifier.
const PARTS: &[(&str, &str)] = &[
    ("custom_data", "n"),
    ("max_stack_size", "v"),
    ("max_damage", "v"),
    ("damage", "v"),
    ("unbreakable", "."),
    ("custom_name", "n"),
    ("minimum_attack_charge", "f"),
    ("item_name", "n"),
    ("item_model", "s"),
    ("lore", "[n]"),
    ("rarity", "v"),
    ("enchantments", "<vv>"),
    ("stored_enchantments", "<vv>"),
    ("attribute_modifiers", "[{type:v,id:s,amount:d,operation:v,slot:v,display:D}]"),
    ("custom_model_data", "{floats:[f],flags:[b],strings:[s],colors:[i]}"),
    ("tooltip_display", "{split:b,hide:b,hidden:[v]}"),
    ("repair_cost", "v"),
    ("enchantment_glint_override", "b"),
    ("food", "{nutrition:v,saturation:f,always:b}"),
    ("use_cooldown", "{seconds:f,group:?s}"),
    ("weapon", "{damage:v,disable:f}"),
    ("enchantable", "v"),
    ("glider", "."),
    ("tooltip_style", "s"),
    ("dye", "v"),
    ("dyed_color", "i"),
    ("map_id", "v"),
    ("map_decorations", "n"),
    ("charged_projectiles", "[I]"),
    ("bundle_contents", "[I]"),
    ("potion_contents", "{potion:?v,color:?i,effects:[{id:v,amplifier:v,duration:v,ambient:b,particles:b,icon:b,hidden:?E}],name:?s}"),
    ("potion_duration_scale", "f"),
    ("suspicious_stew_effects", "[{id:v,duration:v}]"),
    ("writable_book_content", "[{raw:s,filtered:?s}]"),
    ("written_book_content", "{title:{raw:s,filtered:?s},author:s,generation:v,pages:[{raw:n,filtered:?n}],resolved:b}"),
    ("trim", "{material:h,pattern:h}"),
    ("entity_data", "t"),
    ("bucket_entity_data", "n"),
    ("block_entity_data", "t"),
    ("instrument", "h"),
    ("ominous_bottle_amplifier", "v"),
    ("jukebox_playable", "h"),
    ("lodestone_tracker", "{target:?{dimension:s,pos:p},tracked:b}"),
    ("firework_explosion", "{shape:v,colors:[i],fade:[i],trail:b,twinkle:b}"),
    ("fireworks", "{flight:v,explosions:[{shape:v,colors:[i],fade:[i],trail:b,twinkle:b}]}"),
    ("note_block_sound", "s"),
    ("banner_patterns", "[{pattern:h,color:v}]"),
    ("base_color", "v"),
    ("pot_decorations", "{back:?I,left:?I,right:?I,front:?I}"),
    ("container", "[J]"),
    ("profile", "P"),
    ("bees", "[{data:t,ticks:v,min:v}]"),
    ("lock", "n"),
    ("container_loot", "n"),
    ("debug_stick_state", "n"),
    ("recipes", "n"),
    ("painting/variant", "h"),
    ("use_remainder", "I"),
    ("waxed", "."),
    ("block_state", "<ss>"),
];
/// How deep items can be inside of items.
const DEPTH: u32 = 32;

struct Parts<'a, 'b> {
    java: &'a Java,
    r: &'a mut JavaReader<'b>,
}
impl Parts<'_, '_> {
    /// Reads one thing and says how much of the description it used.
    fn one(&mut self, s: &str, depth: u32) -> Result<(Tag, usize), Bad> {
        if depth > DEPTH {
            return Err("items inside of items without end");
        }
        let r = &mut *self.r;
        let tag = match s.as_bytes().first().ok_or("a broken description")? {
            b'v' => r.varint()?.into(),
            b'h' => (r.varint()? - 1).into(),
            b'i' => r.i32()?.into(),
            b'f' => r.f32()?.into(),
            b'd' => r.f64()?.into(),
            b'b' => r.bool()?.into(),
            b's' => r.str()?.into(),
            b'n' => Tag::read_java(r)?.unwrap_or(Tag::map()),
            b'p' => Tag::Ints(r.pos()?.to_vec()),
            b'u' => Tag::Ints(vec![r.i32()?, r.i32()?, r.i32()?, r.i32()?]),
            b'.' => Tag::map(),
            b't' => Tag::map().with("id", r.varint()?).with("data", Tag::read_java(r)?.unwrap_or(Tag::map())),
            b'I' | b'J' => {
                if s.starts_with('J') && !r.bool()? {
                    return Ok((Tag::map(), 1));
                }
                let k = Stack::inside(self.java, r, depth + 1)?;
                Tag::map().with("id", Java::name(&self.java.items, k.id)).with("count", k.count).with("number", k.id)
            }
            b'E' => return Ok((self.one("{amplifier:v,duration:v,ambient:b,particles:b,icon:b,hidden:?E}", depth + 1)?.0, 1)),
            b'P' => {
                let whole = r.bool()?;
                let list = "[{name:s,value:s,signature:?s}]";
                let start = if whole { "{id:u,name:s,properties:" } else { "{name:?s,id:?u,properties:" };
                let mut p = self.one(&format!("{start}{list}}}"), depth + 1)?.0;
                if let Tag::Map(skin) = self.one("{texture:?s,cape:?s,elytra:?s,model:?b}", depth + 1)?.0 {
                    skin.into_iter().for_each(|(k, v)| p.set(&k, v));
                }
                p
            }
            b'D' => {
                if r.varint()? == 2 {
                    Tag::read_java(r)?;
                }
                Tag::map()
            }
            b'?' => {
                let there = r.bool()?;
                let rest = &s[1..];
                return match there {
                    true => self.one(rest, depth).map(|(t, n)| (t, n + 1)),
                    false => Ok((Tag::List(vec![]), 1 + length(rest))),
                };
            }
            b'[' => {
                let n = r.count(1)?;
                let l = (0..n).map(|_| Ok(self.one(&s[1..], depth + 1)?.0)).collect::<Result<Vec<_>, Bad>>()?;
                return Ok((Tag::List(l), length(s)));
            }
            b'<' => {
                let n = r.count(2)?;
                let mut l = vec![];
                for _ in 0..n {
                    let (k, used) = self.one(&s[1..], depth + 1)?;
                    l.push(Tag::map().with("id", k).with("value", self.one(&s[1 + used..], depth + 1)?.0));
                }
                return Ok((Tag::List(l), length(s)));
            }
            b'{' => {
                let mut m = vec![];
                let mut at = 1;
                while !s[at..].starts_with('}') {
                    let (name, rest) = s[at..].split_once(':').ok_or("a broken description")?;
                    let (v, n) = self.one(rest, depth + 1)?;
                    m.push((name.to_owned(), v));
                    at += name.len() + 1 + n;
                    at += s[at..].starts_with(',') as usize;
                }
                return Ok((Tag::Map(m), at + 1));
            }
            _ => return Err("a broken description"),
        };
        Ok((tag, 1))
    }
}
/// The length of the first thing in a description.
fn length(s: &str) -> usize {
    let mut depth = 0;
    for (i, c) in s.bytes().enumerate() {
        match c {
            b'?' => continue,
            b'{' | b'[' | b'<' => depth += 1,
            b'}' | b']' | b'>' => depth -= 1,
            _ => {}
        }
        if depth <= 0 {
            return i + 1;
        }
    }
    s.len()
}

impl Stack {
    pub fn new(id: i32, count: i32) -> Self {
        Self { id, count, ..Self::default() }
    }
    pub fn is_empty(&self) -> bool {
        self.count <= 0 || self.id <= 0
    }
    pub fn same(&self, o: &Self) -> bool {
        !self.is_empty() && !o.is_empty() && self.id == o.id && self.parts == o.parts && self.removed == o.removed
    }
    /// Splits off up to `n` items.
    pub fn take(&mut self, n: i32) -> Self {
        let n = n.clamp(0, self.count);
        let out = Self { count: n, ..self.clone() };
        self.count -= n;
        if self.count <= 0 {
            *self = Self::default();
        }
        if n == 0 { Self::default() } else { out }
    }
    pub fn part(&self, java: &Java, name: &str) -> Option<&Tag> {
        self.parts.iter().find(|p| Java::name(&java.components, p.0) == name).map(|p| &p.2)
    }
    pub fn max(&self, java: &Java) -> i32 {
        self.part(java, "max_stack_size").and_then(Tag::number).map_or(java.tables.max_stack(self.id), |n| n as i32)
    }

    pub fn read(java: &Java, r: &mut JavaReader) -> Result<Self, Bad> {
        Self::any(java, r, 0)
    }
    fn any(java: &Java, r: &mut JavaReader, depth: u32) -> Result<Self, Bad> {
        let count = r.varint()?;
        if count <= 0 {
            return Ok(Self::default());
        }
        let id = r.varint()?;
        Self::rest(java, r, id, count, depth)
    }
    pub fn read_inside(java: &Java, r: &mut JavaReader) -> Result<Self, Bad> {
        Self::inside(java, r, 0)
    }
    /// Items inside of other items put the kind first.
    fn inside(java: &Java, r: &mut JavaReader, depth: u32) -> Result<Self, Bad> {
        let id = r.varint()?;
        let count = r.varint()?;
        Self::rest(java, r, id, count, depth)
    }
    fn rest(java: &Java, r: &mut JavaReader, id: i32, count: i32, depth: u32) -> Result<Self, Bad> {
        let (added, removed) = (r.count(1)?, r.count(1)?);
        let mut s = Self::new(id, count);
        for _ in 0..added {
            let kind = r.varint()?;
            let name = Java::name(&java.components, kind);
            // all the kinds of animals are a number
            let layout = PARTS.iter().find(|p| p.0 == name).map(|p| p.1).or(name.contains('/').then_some("v")).ok_or("an unknown item component")?;
            let before = *r;
            let tag = Parts { java, r: &mut *r }.one(layout, depth)?.0;
            s.parts.push((kind, before.0[..before.left() - r.left()].to_vec(), tag));
        }
        for _ in 0..removed {
            s.removed.push(r.varint()?);
        }
        Ok(s)
    }
    /// The form for the creative menu, where every component has its length.
    pub fn write_creative(&self, w: JavaWriter) -> JavaWriter {
        if self.is_empty() {
            return w.varint(0);
        }
        let mut w = w.varint(self.count).varint(self.id).varint(self.parts.len() as i32).varint(self.removed.len() as i32);
        for (kind, bytes, _) in &self.parts {
            w = w.varint(*kind).varint(bytes.len() as i32);
            w.0.extend(bytes);
        }
        for r in &self.removed {
            w = w.varint(*r);
        }
        w
    }
}

/// Bedrock's numbers of the enchantments are their places in this list.
pub const ENCHANTMENTS: [&str; 42] = [
    "protection",
    "fire_protection",
    "feather_falling",
    "blast_protection",
    "projectile_protection",
    "thorns",
    "respiration",
    "depth_strider",
    "aqua_affinity",
    "sharpness",
    "smite",
    "bane_of_arthropods",
    "knockback",
    "fire_aspect",
    "looting",
    "efficiency",
    "silk_touch",
    "unbreaking",
    "fortune",
    "power",
    "punch",
    "flame",
    "infinity",
    "luck_of_the_sea",
    "lure",
    "frost_walker",
    "mending",
    "binding_curse",
    "vanishing_curse",
    "impaling",
    "riptide",
    "loyalty",
    "channeling",
    "multishot",
    "piercing",
    "quick_charge",
    "soul_speed",
    "swift_sneak",
    "wind_burst",
    "density",
    "breach",
    "lunge",
];
/// The same for potions.
const POTIONS: [&str; 47] = [
    "water",
    "mundane",
    "luck",
    "thick",
    "awkward",
    "night_vision",
    "long_night_vision",
    "invisibility",
    "long_invisibility",
    "leaping",
    "long_leaping",
    "strong_leaping",
    "fire_resistance",
    "long_fire_resistance",
    "swiftness",
    "long_swiftness",
    "strong_swiftness",
    "slowness",
    "long_slowness",
    "water_breathing",
    "long_water_breathing",
    "healing",
    "strong_healing",
    "harming",
    "strong_harming",
    "poison",
    "long_poison",
    "strong_poison",
    "regeneration",
    "long_regeneration",
    "strong_regeneration",
    "strength",
    "long_strength",
    "strong_strength",
    "weakness",
    "long_weakness",
    "",
    "turtle_master",
    "long_turtle_master",
    "strong_turtle_master",
    "slow_falling",
    "long_slow_falling",
    "strong_slowness",
    "wind_charged",
    "weaving",
    "oozing",
    "infested",
];
/// Java's colors of fireworks, in the order of Bedrock's dyes.
const FIREWORKS: [i32; 16] = [
    0x1E1B1B, 0xB3312C, 0x3B511A, 0x51301A, 0x253192, 0x7B2FBE, 0x287697, 0xABABAB, 0x434343, 0xD88198, 0x41CD34, 0xDECF2A, 0x6689D3, 0xC354CD,
    0xEB8844, 0xF0F0F0,
];
fn explosion(e: &Tag) -> Tag {
    let far = |a: i32, b: i32| [16, 8, 0].map(|s| ((a >> s & 255) - (b >> s & 255)).pow(2)).iter().sum::<i32>();
    let near = |c: &Tag| (0..16).min_by_key(|i| far(FIREWORKS[*i as usize], c.number().unwrap_or(0.0) as i32)).unwrap_or(0u8);
    let colors = |key: &str| Tag::Bytes(e.get(key).map_or(&[][..], Tag::list).iter().map(near).collect());
    Tag::map()
        .with("FireworkType", e.int("shape") as i8)
        .with("FireworkColor", colors("colors"))
        .with("FireworkFade", colors("fade"))
        .with("FireworkTrail", e.int("trail") as i8)
        .with("FireworkFlicker", e.int("twinkle") as i8)
}

/// An item the way Bedrock wants it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub id: i16,
    pub count: u16,
    pub data: u32,
    pub block: u32,
    pub nbt: Option<Tag>,
}
impl Bedrock {
    pub fn show(&self, java: &Java, s: &Stack) -> Shown {
        if s.is_empty() {
            return Shown::default();
        }
        let item = self.item(s.id);
        let name = Java::name(&java.items, s.id);
        let mut out = Shown { id: item.id, count: s.count.clamp(1, 255) as u16, data: item.data, block: item.block, nbt: None };
        if s.parts.is_empty() {
            return out;
        }
        let mut nbt = Tag::map();
        let (mut lore, mut title): (Vec<Tag>, Option<String>) = (vec![], None);
        let mut enchantments = vec![];
        let hidden =
            s.part(java, "tooltip_display").and_then(|t| t.get("hidden")).map_or(vec![], |l| l.list().iter().filter_map(Tag::number).collect());
        for (kind, _, t) in &s.parts {
            let part = Java::name(&java.components, *kind);
            let seen = !hidden.contains(&(*kind as f64));
            match part {
                "custom_name" => title = Some(format!("§o{}", java.show(t))),
                "item_name" if title.is_none() => title = Some(java.show(t)),
                "lore" if seen => lore.extend(t.list().iter().map(|l| Tag::Text(format!("§r§5§o{}", java.show(l))))),
                "damage" => nbt.set("Damage", t.number().unwrap_or(0.0) as i32),
                "unbreakable" => {
                    nbt.set("Unbreakable", 1i8);
                    if seen {
                        lore.push("§r§9Unbreakable".into());
                    }
                }
                "enchantments" | "stored_enchantments" => {
                    for e in t.list() {
                        let (name, level) = (Java::name(&java.enchantments, e.int("id")), e.int("value"));
                        match ENCHANTMENTS.iter().position(|n| *n == name) {
                            Some(id) => enchantments.push(Tag::map().with("id", id as i16).with("lvl", level as i16)),
                            None => {
                                let text = java.texts.get(&format!("enchantment.minecraft.{name}")).map_or(name, |s| s);
                                lore.insert(0, format!("§r§7{text} {level}").into());
                            }
                        }
                    }
                }
                "enchantment_glint_override" if t.number() == Some(1.0) && enchantments.is_empty() => nbt.set("ench", Tag::List(vec![])),
                "repair_cost" if t.number() != Some(0.0) => nbt.set("RepairCost", t.clone()),
                "dyed_color" => nbt.set("customColor", t.number().unwrap_or(0.0) as i32 | 0xFFu32.wrapping_shl(24) as i32),
                "potion_contents" => {
                    let potion = t.get("potion").and_then(Tag::number).map(|p| Java::name(&java.potions, p as i32));
                    if let Some(id) = potion.and_then(|p| POTIONS.iter().position(|n| *n == p)) {
                        out.data = if name == "tipped_arrow" { id as u32 + 1 } else { id as u32 };
                    }
                    for e in t.get("effects").map_or(&[][..], Tag::list) {
                        let effect = Java::name(&java.effects, e.int("id"));
                        let text = java.texts.get(&format!("effect.minecraft.{effect}")).map_or(effect, |s| s);
                        let time = e.int("duration") / 20;
                        lore.push(format!("§r§9{text} {} ({}:{:02})", e.int("amplifier") + 1, time / 60, time % 60).into());
                    }
                }
                "firework_explosion" => nbt.set("FireworksItem", explosion(t)),
                "fireworks" => {
                    let l = t.get("explosions").map_or(&[][..], Tag::list).iter().map(explosion).collect::<Vec<_>>();
                    if seen {
                        lore.push(format!("§r§7Flight Duration: {}", t.int("flight")).into());
                    }
                    nbt.set("Fireworks", Tag::map().with("Flight", t.int("flight") as i8).with("Explosions", l));
                }
                "charged_projectiles" => {
                    if let Some(p) = t.list().first() {
                        let shot = self.named(p.str("id").unwrap_or("arrow"));
                        let name = self.name_of(shot).unwrap_or("arrow");
                        nbt.set("chargedItem", Tag::map().with("Name", format!("minecraft:{name}")).with("Count", 1i8).with("Damage", 0i16));
                    }
                }
                "writable_book_content" => {
                    let page = |p: &Tag| Tag::map().with("photoname", "").with("text", p.str("raw").unwrap_or(""));
                    nbt.set("pages", t.list().iter().take(50).map(page).collect::<Vec<_>>());
                }
                "written_book_content" => {
                    let short = |s: String| s.chars().take(256).collect::<String>();
                    let page = |p: &Tag| Tag::map().with("photoname", "").with("text", short(p.get("raw").map_or(String::new(), |t| java.show(t))));
                    nbt.set("pages", t.get("pages").map_or(&[][..], Tag::list).iter().take(50).map(page).collect::<Vec<_>>());
                    let name = short(t.get("title").and_then(|t| t.str("raw")).unwrap_or("").to_owned());
                    nbt.set("title", name.clone());
                    title.get_or_insert(name);
                    nbt.set("author", short(t.str("author").unwrap_or("").to_owned()));
                    nbt.set("generation", t.int("generation"));
                }
                "trim" => {
                    let (m, p) = (Java::name(&java.trims.0, t.int("material")), Java::name(&java.trims.1, t.int("pattern")));
                    nbt.set("Trim", Tag::map().with("Material", m).with("Pattern", p));
                }
                "map_id" => {
                    let n = t.number().unwrap_or(0.0);
                    nbt.set("map_uuid", n as i64);
                    nbt.set("map_name_index", n as i32);
                    nbt.set("map_display_players", 1i8);
                }
                "banner_patterns" => nbt.set("Patterns", java.patterns(t)),
                "container" | "bundle_contents" if seen => {
                    for i in t.list().iter().filter(|i| i.str("id").is_some()).take(5) {
                        let id = i.str("id").unwrap_or("");
                        let text = java.item_name(id);
                        lore.push(format!("§r§7{text} x{}", i.int("count")).into());
                    }
                }
                "ominous_bottle_amplifier" => out.data = t.number().unwrap_or(0.0) as u32,
                "instrument" => out.data = t.number().unwrap_or(0.0) as u32,
                _ => {}
            }
        }
        if !enchantments.is_empty() {
            nbt.set("ench", enchantments);
        }
        if title.is_some() || !lore.is_empty() {
            let mut display = Tag::map();
            if let Some(t) = title {
                display.set("Name", t);
            }
            if !lore.is_empty() {
                display.set("Lore", lore);
            }
            nbt.set("display", display);
        }
        if nbt != Tag::map() {
            out.nbt = Some(nbt);
        }
        out
    }
    fn user_data(&self, s: &Shown) -> Writer {
        let mut w = Writer::new();
        if s.id == 0 {
            return w;
        }
        match &s.nbt {
            Some(t) => {
                w.i16(-1).u8(1);
                t.write_little(&mut w);
            }
            None => _ = w.i16(0),
        }
        w.i32(0).i32(0);
        if s.id == self.shield {
            w.i64(0);
        }
        w
    }
    /// An item in a slot; `net` is a number for this one stack, which the client uses to talk about it.
    pub fn write_item(&self, w: &mut Writer, s: &Shown, net: i32) {
        w.i16(s.id).u16(s.count).uvar(s.data);
        w.opt(Some(net).filter(|_| s.id != 0), |w, n| _ = w.var(n));
        w.uvar(s.block).blob(&self.user_data(s).0);
    }
    /// An item that isn't in a slot, such as the result of a recipe.
    pub fn write_instance(&self, w: &mut Writer, s: &Shown) {
        w.var(s.id as i32).u16(s.count).uvar(s.data).var(s.block as i32).blob(&self.user_data(s).0);
    }
}
impl Java {
    pub fn item_name<'a>(&'a self, id: &'a str) -> &'a str {
        let find = |kind: &str| self.texts.get(&format!("{kind}.minecraft.{id}"));
        find("item").or_else(|| find("block")).map_or(id, |s| s)
    }
    /// Patterns of a banner, from the item or the block.
    pub fn patterns(&self, t: &Tag) -> Tag {
        let one = |p: &Tag| {
            let name = p.str("pattern").map_or_else(|| Java::name(&self.banners, p.int("pattern")), |s| s.strip_prefix("minecraft:").unwrap_or(s));
            let color = p.str("color").and_then(|c| COLORS.iter().position(|n| *n == c)).map_or(p.int("color"), |c| c as i32);
            let code = BANNERS.iter().find(|b| b.0 == name).map_or("", |b| b.1);
            Tag::map().with("Pattern", code).with("Color", 15 - color)
        };
        Tag::List(t.list().iter().map(one).collect())
    }
}
pub const COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];
const BANNERS: [(&str, &str); 42] = [
    ("square_bottom_left", "bl"),
    ("square_bottom_right", "br"),
    ("square_top_left", "tl"),
    ("square_top_right", "tr"),
    ("stripe_bottom", "bs"),
    ("stripe_top", "ts"),
    ("stripe_left", "ls"),
    ("stripe_right", "rs"),
    ("stripe_center", "cs"),
    ("stripe_middle", "ms"),
    ("stripe_downright", "drs"),
    ("stripe_downleft", "dls"),
    ("small_stripes", "ss"),
    ("cross", "cr"),
    ("straight_cross", "sc"),
    ("triangle_bottom", "bt"),
    ("triangle_top", "tt"),
    ("triangles_bottom", "bts"),
    ("triangles_top", "tts"),
    ("diagonal_left", "ld"),
    ("diagonal_up_right", "rd"),
    ("diagonal_up_left", "lud"),
    ("diagonal_right", "rud"),
    ("circle", "mc"),
    ("rhombus", "mr"),
    ("half_vertical", "vh"),
    ("half_horizontal", "hh"),
    ("half_vertical_right", "vhr"),
    ("half_horizontal_bottom", "hhb"),
    ("border", "bo"),
    ("curly_border", "cbo"),
    ("gradient", "gra"),
    ("gradient_up", "gru"),
    ("bricks", "bri"),
    ("creeper", "cre"),
    ("skull", "sku"),
    ("flower", "flo"),
    ("mojang", "moj"),
    ("globe", "glb"),
    ("piglin", "pig"),
    ("flow", "flw"),
    ("guster", "gus"),
];

/// The number of a loom's button for a pattern that needs no item, by Bedrock's short name of the pattern.
pub fn free_pattern(code: &str) -> Option<i32> {
    const ITEMS: [&str; 10] = ["curly_border", "bricks", "creeper", "skull", "flower", "mojang", "globe", "piglin", "flow", "guster"];
    BANNERS.iter().filter(|b| !ITEMS.contains(&b.0)).position(|b| b.1 == code).map(|i| i as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_descriptions_are_right() {
        // zeros are valid for everything, and every description has to end where the text ends
        let java = Java::new(&|_| vec!["damage".into()], vec![], Default::default());
        for (name, layout) in PARTS {
            assert_eq!(length(layout), layout.len(), "{name}");
            let used = Parts { java: &java, r: &mut JavaReader(&[0; 300]) }.one(layout, 0).unwrap().1;
            assert_eq!(used, layout.len(), "{name}");
        }
        // an item with a component, and one that is too long
        let s = Stack::read(&java, &mut JavaReader(&[3, 7, 1, 1, 0, 9, 0])).unwrap();
        assert_eq!((s.id, s.count, s.parts[0].1.as_slice(), &s.parts[0].2, s.removed), (7, 3, &[9u8][..], &Tag::Int(9), vec![0]));
        assert!(Stack::read(&java, &mut JavaReader(&[3, 7, 100, 1, 0, 9])).is_err());
    }
}
