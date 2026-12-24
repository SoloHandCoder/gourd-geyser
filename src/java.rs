//! What the Java side of the server calls things, and how its packets are read and written. Everything is looked up by name
//! when the plugin starts, so a new version that moves numbers around does no harm.
use crate::io::Bad;
use crate::tables::Tables;
use std::collections::HashMap;

/// One state of a block, such as `oak_log[axis=y]`.
#[derive(Clone, Debug)]
pub struct State {
    pub name: String,
    pub props: String,
    /// There is water in the block, too. Bedrock keeps that in a second layer.
    pub wet: bool,
    pub air: bool,
}
impl State {
    /// The value of a property.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.props.split(',').find_map(|p| p.strip_prefix(key)?.strip_prefix('='))
    }
    pub fn is(&self, key: &str, value: &str) -> bool {
        self.get(key) == Some(value)
    }
}
#[derive(Default)]
pub struct Java {
    /// Names of the packets by number.
    pub s2c: Vec<String>,
    c2s: HashMap<String, i32>,
    pub states: Vec<State>,
    pub items: Vec<String>,
    item_numbers: HashMap<String, i32>,
    pub biomes: Vec<String>,
    pub dimensions: Vec<String>,
    pub entities: Vec<String>,
    pub block_entities: Vec<String>,
    pub sounds: Vec<String>,
    pub particles: Vec<String>,
    pub effects: Vec<String>,
    pub attributes: Vec<String>,
    pub menus: Vec<String>,
    pub components: Vec<String>,
    pub enchantments: Vec<String>,
    pub blocks: Vec<String>,
    pub recipe_displays: Vec<String>,
    pub slot_displays: Vec<String>,
    pub potions: Vec<String>,
    /// Armor trims: materials and patterns.
    pub trims: (Vec<String>, Vec<String>),
    pub banners: Vec<String>,
    pub paintings: Vec<String>,
    pub songs: Vec<String>,
    /// Kinds of arguments of commands.
    pub arguments: Vec<String>,
    /// Kinds of marks on maps.
    pub map_marks: Vec<String>,
    /// Registries of the kinds of animals, by name.
    pub variants: HashMap<&'static str, Vec<String>>,
    pub texts: HashMap<String, String>,
    pub tables: Tables,
    /// Which items belong together, by the name of the tag.
    pub item_tags: HashMap<String, Vec<i32>>,
}
/// Animals that have kinds.
const VARIANTS: [&str; 7] = ["cat", "cow", "wolf", "frog", "pig", "chicken", "zombie_nautilus"];
impl Java {
    /// `list` gives the names of a registry in order of their number, `states` all block states in the same way.
    pub fn new(list: &dyn Fn(&str) -> Vec<String>, states: Vec<String>, texts: HashMap<String, String>) -> Self {
        let list = |n: &str| -> Vec<String> { list(n).into_iter().map(|n| n.strip_prefix("minecraft:").map_or(n.clone(), str::to_owned)).collect() };
        let numbers = |l: &[String]| l.iter().cloned().zip(0..).collect();
        let state = |s: String| {
            let (name, props) = s.strip_suffix(']').and_then(|s| s.split_once('[')).unwrap_or((&s, ""));
            let always = ["seagrass", "tall_seagrass", "kelp", "kelp_plant", "bubble_column"];
            State {
                wet: props.split(',').any(|p| p == "waterlogged=true") || always.contains(&name),
                air: matches!(name, "air" | "cave_air" | "void_air"),
                name: name.into(),
                props: props.into(),
            }
        };
        let items = list("item");
        let (blocks, particles, entities) = (list("block"), list("particle_type"), list("entity_type"));
        let tables = Tables::new(&items, &blocks, &particles, &entities);
        let item_numbers: HashMap<String, i32> = numbers(&items);
        let tag = |t: String| {
            let of = list(&format!("tag/item/{t}")).iter().filter_map(|i| item_numbers.get(i).copied()).collect();
            (t, of)
        };
        let item_tags = list("tag/item").into_iter().map(tag).collect();
        Self {
            item_tags,
            s2c: list("packet/play_s2c"),
            c2s: numbers(&list("packet/play_c2s")),
            states: states.into_iter().map(state).collect(),
            item_numbers,
            items,
            biomes: list("worldgen/biome"),
            dimensions: list("dimension_type"),
            entities,
            block_entities: list("block_entity_type"),
            sounds: list("sound_event"),
            particles,
            effects: list("mob_effect"),
            attributes: list("attribute"),
            menus: list("menu"),
            components: list("data_component_type"),
            enchantments: list("enchantment"),
            blocks,
            recipe_displays: list("recipe_display"),
            slot_displays: list("slot_display"),
            potions: list("potion"),
            trims: (list("trim_material"), list("trim_pattern")),
            banners: list("banner_pattern"),
            paintings: list("painting_variant"),
            songs: list("jukebox_song"),
            arguments: list("command_argument_type"),
            map_marks: list("map_decoration_type"),
            variants: VARIANTS.iter().map(|v| (*v, list(&format!("{v}_variant")))).collect(),
            texts,
            tables,
        }
    }
    /// The number of a packet to the server, -1 if this version doesn't have it.
    pub fn c2s(&self, name: &str) -> i32 {
        self.c2s.get(name).copied().unwrap_or(-1)
    }
    pub fn item(&self, name: &str) -> i32 {
        self.item_numbers.get(name).copied().unwrap_or(0)
    }
    pub fn state(&self, n: i32) -> Option<&State> {
        self.states.get(n as usize)
    }
    pub fn name(list: &[String], n: i32) -> &str {
        list.get(n as usize).map_or("", |s| s)
    }
}

/// Java's numbers: big endian.
#[derive(Clone, Copy, Debug)]
pub struct JavaReader<'a>(pub &'a [u8]);
macro_rules! numbers {
    ($($t:ident)*) => {
        impl JavaReader<'_> {
            $(pub fn $t(&mut self) -> Result<$t, Bad> {
                Ok($t::from_be_bytes(self.take(size_of::<$t>())?.try_into().map_err(|_| "it ends too early")?))
            })*
        }
        impl JavaWriter {
            $(pub fn $t(mut self, v: $t) -> Self {
                self.0.extend(v.to_be_bytes());
                self
            })*
        }
    };
}
numbers!(u8 i8 u16 i16 u32 i32 u64 i64 f32 f64 u128);
impl<'a> JavaReader<'a> {
    pub fn left(&self) -> usize {
        self.0.len()
    }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8], Bad> {
        let (a, b) = self.0.split_at_checked(n).ok_or("it ends too early")?;
        self.0 = b;
        Ok(a)
    }
    pub fn bool(&mut self) -> Result<bool, Bad> {
        Ok(self.u8()? != 0)
    }
    pub fn varint(&mut self) -> Result<i32, Bad> {
        Ok(self.long(5)? as i32)
    }
    pub fn varlong(&mut self) -> Result<i64, Bad> {
        Ok(self.long(10)? as i64)
    }
    fn long(&mut self, max: u32) -> Result<u64, Bad> {
        let mut v = 0u64;
        for i in 0..max {
            let b = self.u8()?;
            v |= ((b & 127) as u64).wrapping_shl(7 * i);
            if b < 128 {
                return Ok(v);
            }
        }
        Err("a number in it is too long")
    }
    pub fn count(&mut self, min: usize) -> Result<usize, Bad> {
        let n = self.varint()?.max(0) as usize;
        if n.saturating_mul(min) > self.left() { Err("a list in it is too long") } else { Ok(n) }
    }
    pub fn str(&mut self) -> Result<&'a str, Bad> {
        let n = self.count(1)?;
        std::str::from_utf8(self.take(n)?).map_err(|_| "a text in it isn't UTF-8")
    }
    /// A name without `minecraft:`.
    pub fn id(&mut self) -> Result<&'a str, Bad> {
        self.str().map(|s| s.strip_prefix("minecraft:").unwrap_or(s))
    }
    pub fn pos(&mut self) -> Result<[i32; 3], Bad> {
        let v = self.i64()?;
        Ok([(v >> 38) as i32, (v << 52 >> 52) as i32, (v << 26 >> 38) as i32])
    }
    pub fn vec3(&mut self) -> Result<[f64; 3], Bad> {
        Ok([self.f64()?, self.f64()?, self.f64()?])
    }
    /// Speeds: three numbers in few bytes.
    pub fn small_vec3(&mut self) -> Result<[f64; 3], Bad> {
        let low = self.u8()? as u64;
        if low == 0 {
            return Ok([0.0; 3]);
        }
        let v = low | (self.u8()? as u64) << 8 | (self.u32()? as u64) << 16;
        let mut scale = low & 3;
        if low & 4 != 0 {
            scale |= (self.varint()? as u32 as u64) << 2;
        }
        Ok([3, 18, 33].map(|o| (((v >> o & 32767) as f64).min(32766.0) * 2.0 / 32766.0 - 1.0) * scale as f64))
    }
    pub fn opt<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, Bad>) -> Result<Option<T>, Bad> {
        if self.bool()? { f(self).map(Some) } else { Ok(None) }
    }
}
/// The content of a packet to the server.
#[derive(Clone, Debug, Default)]
pub struct JavaWriter(pub Vec<u8>);
impl JavaWriter {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn bool(self, v: bool) -> Self {
        self.u8(v as u8)
    }
    pub fn varint(mut self, v: i32) -> Self {
        let mut v = v as u32;
        while v > 127 {
            self.0.push(v as u8 | 128);
            v >>= 7;
        }
        self.0.push(v as u8);
        self
    }
    pub fn str(self, s: &str) -> Self {
        let mut w = self.varint(s.len() as i32);
        w.0.extend(s.as_bytes());
        w
    }
    pub fn pos(self, [x, y, z]: [i32; 3]) -> Self {
        self.i64((x as i64 & 0x3FFFFFF) << 38 | (z as i64 & 0x3FFFFFF) << 12 | (y as i64 & 0xFFF))
    }
    /// A small vector that is 0 in every direction, or one with the given height.
    pub fn small_vec3(self, v: [f64; 3]) -> Self {
        let max = v.iter().fold(0.0f64, |a, b| a.max(b.abs()));
        if !max.is_finite() || max < 3.1e-5 {
            return self.u8(0);
        }
        let scale = (max.ceil() as u64).min(3);
        let pack = |c: f64| ((c / scale as f64 * 0.5 + 0.5).clamp(0.0, 1.0) * 32766.0).round() as u64;
        let bits = scale | pack(v[0]) << 3 | pack(v[1]) << 18 | pack(v[2]) << 33;
        self.u8(bits as u8).u8((bits >> 8) as u8).u32((bits >> 16) as u32)
    }
}
