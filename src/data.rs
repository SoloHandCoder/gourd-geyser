//! What Java's blocks, items and biomes are called in Bedrock. The files in `data/` are made by `tools/make_data.py`.
use crate::io::{Bad, Reader, Writer};
use crate::java::Java;
use crate::versions;
use std::collections::HashMap;

const BLOCKS: &[u8] = include_bytes!("../data/blocks.bin");
const ITEMS: &[u8] = include_bytes!("../data/items.bin");
const WORLD: &[u8] = include_bytes!("../data/world.bin");

/// What an item is in Bedrock.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Item {
    pub id: i16,
    /// The number that tells items with the same id apart, such as the colors of beds.
    pub data: u32,
    /// The block that is drawn for the item, 0 for none.
    pub block: u32,
}
/// Everything that depends on the version of a client.
pub struct Bedrock {
    pub protocol: u32,
    /// Bedrock's number for each of Java's block states.
    pub blocks: Vec<u32>,
    pub air: u32,
    pub water: u32,
    /// Item frames, which are blocks in Bedrock, by direction: normal ones and glowing ones.
    pub frames: [Vec<u32>; 2],
    /// By Java's number of the item.
    pub items: Vec<Item>,
    names: HashMap<String, i16>,
    /// Shields are described with one number more than other items.
    pub shield: i16,
    back: HashMap<(i16, u32), i32>,
    /// The Java item of every entry of the creative menu, by the number of the entry.
    pub creative: Vec<Option<i32>>,
    /// By Java's number of the biome.
    pub biomes: Vec<u16>,
    // whole packets
    pub item_packet: Writer,
    pub creative_packet: Writer,
    pub biome_packet: Writer,
    pub entity_packet: Writer,
    /// A part of "StartGame".
    pub block_properties: Writer,
}
fn unpack(data: &[u8]) -> Vec<u8> {
    miniz_oxide::inflate::decompress_to_vec(data).expect("the plugin's own data")
}

impl Bedrock {
    pub fn new(protocol: u32, java: &Java) -> Self {
        Self::read(protocol, java).expect("the plugin's own data")
    }
    /// Which column of the files belongs to a version. 26.45 has the blocks and items of 26.40.
    fn column(protocol: u32) -> usize {
        [versions::V26_70, versions::V26_60, versions::V26_50].iter().position(|v| protocol >= *v).map_or(0, |i| 3 - i)
    }
    fn read(protocol: u32, java: &Java) -> Result<Self, Bad> {
        let column = Self::column(protocol);
        let blocks = unpack(BLOCKS);
        let mut r = Reader(&blocks);
        let columns = r.uvar()? as usize;
        for _ in 0..columns {
            (r.uvar()?, r.uvar()?);
        }
        let mut known: HashMap<String, Vec<u32>> = HashMap::new();
        for _ in 0..r.uvar()? {
            let name = r.str()?;
            let states = r.uvar()? as usize;
            let mut steps = vec![0i32; states];
            let mut mine = vec![];
            for c in 0..columns {
                for s in &mut steps {
                    *s += r.var()?;
                }
                if c == column {
                    let mut n = 0;
                    mine = steps.iter().map(|s| (n += s, n as u32).1).collect();
                }
            }
            known.insert(name, mine);
        }
        let unknown = known.get("stone").map_or(0, |s| s[0]);
        let mut blocks = Vec::with_capacity(java.states.len());
        let mut first = 0;
        for (i, s) in java.states.iter().enumerate() {
            if i > 0 && java.states[i - 1].name != s.name {
                first = i;
            }
            // a block that is newer than this plugin looks like stone, so nobody falls through it
            blocks.push(known.get(&s.name).map_or(unknown, |k| k[(i - first).min(k.len() - 1)]));
        }
        let of = |name: &str| known.get(name).map_or(0, |s| s[0]);
        let (air, water) = (of("air"), of("water"));
        let frames = ["frame", "glow_frame"].map(|n| known.get(&format!("bedrock:{n}")).cloned().unwrap_or_default());

        let data = unpack(ITEMS);
        let mut r = Reader(&data);
        let list = |r: &mut Reader| -> Result<Vec<String>, Bad> { (0..r.uvar()?).map(|_| r.str()).collect() };
        let bedrock_names = list(&mut r)?;
        let nbts = (0..r.uvar()?).map(|_| Ok(r.blob()?.to_vec())).collect::<Result<Vec<_>, Bad>>()?;
        let java_names = list(&mut r)?;
        let block = |r: &mut Reader| -> Result<Option<u32>, Bad> { Ok(r.uvar()?.checked_sub(1)) };
        let mut found = None;
        for c in 0..columns {
            let mut ids = vec![0i16; bedrock_names.len()];
            let mut packet = Writer::new();
            let (mut count, mut last) = (0, 0);
            for (i, name) in bedrock_names.iter().enumerate() {
                let Some(flags) = r.uvar()?.checked_sub(1) else { continue };
                last += r.var()?;
                let components = &nbts[r.uvar()? as usize];
                ids[i] = last as i16;
                count += 1;
                packet.str(&format!("minecraft:{name}")).i16(last as i16).bool(flags & 4 != 0).var((flags & 3) as i32);
                // no components: an empty compound
                packet.bytes(if components.is_empty() { &[10, 0, 0] } else { components });
            }
            let mut items: HashMap<&str, Item> = HashMap::new();
            for name in &java_names {
                let (id, data) = (ids[r.uvar()? as usize], r.uvar()?);
                items.insert(name, Item { id, data, block: block(&mut r)?.unwrap_or(0) });
            }
            let mut creative = Writer::new();
            let groups = r.uvar()?;
            creative.uvar(groups);
            let instance = |w: &mut Writer, id: i16, data: u32, block: u32, nbt: &[u8]| {
                let mut user = Writer::new();
                match nbt.is_empty() {
                    true => user.i16(0),
                    false => user.i16(-1).u8(1).bytes(nbt),
                };
                user.i32(0).i32(0);
                if Some(&id) == items.get("shield").map(|s| &s.id) {
                    user.i64(0);
                }
                if id == 0 {
                    user.0.clear();
                }
                w.var(id as i32).u16((id != 0) as u16).uvar(data).var(block as i32).blob(&user.0);
            };
            for _ in 0..groups {
                let (category, name) = (r.uvar()?, r.str()?);
                let icon = ids[r.uvar()? as usize];
                creative.u8(category as u8).str(&name);
                instance(&mut creative, icon, 0, block(&mut r)?.unwrap_or(0), &[]);
            }
            let entries = r.uvar()?;
            creative.uvar(entries);
            let mut menu = vec![None];
            for n in 0..entries {
                let (id, data, b) = (ids[r.uvar()? as usize], r.uvar()?, block(&mut r)?.unwrap_or(0));
                let nbt = &nbts[r.uvar()? as usize];
                let group = r.uvar()?;
                creative.uvar(n + 1);
                instance(&mut creative, id, data, b, nbt);
                creative.uvar(group);
                menu.push(Some((id, data, b)));
            }
            if c == column {
                let mut all = Writer::new();
                all.uvar(count).bytes(&packet.0);
                let names = bedrock_names.iter().zip(&ids).filter(|(_, id)| **id != 0).map(|(n, id)| (n.clone(), *id)).collect();
                let items: Vec<Item> = java.items.iter().map(|n| items.get(n.as_str()).copied().unwrap_or_default()).collect();
                found = Some((names, items, all, creative, menu));
            }
        }
        let (names, items, item_packet, creative_packet, menu): (HashMap<String, i16>, Vec<Item>, _, _, _) = found.ok_or("no such version")?;
        let mut items = items;
        // air has to stay nothing, and what is newer than this plugin needs to be visible
        let barrier = Item { id: names.get("barrier").copied().unwrap_or(1), ..Item::default() };
        for (i, item) in items.iter_mut().enumerate() {
            if java.items[i] != "air" && item.id == 0 {
                *item = barrier;
            }
        }
        let mut back = HashMap::new();
        let mut by_block = HashMap::new();
        for (i, item) in items.iter().enumerate() {
            back.entry((item.id, item.data)).or_insert(i as i32);
            by_block.entry((item.id, item.block)).or_insert(i as i32);
        }
        let creative = menu
            .iter()
            .map(|m| m.and_then(|(id, data, b)| by_block.get(&(id, b)).filter(|_| b != 0).or_else(|| back.get(&(id, data))).copied()))
            .collect();

        let data = unpack(WORLD);
        let mut r = Reader(&data);
        let mut ids = HashMap::new();
        for _ in 0..r.uvar()? {
            ids.insert(r.str()?, r.uvar()? as u16);
        }
        let biomes = java.biomes.iter().map(|n| ids.get(n).copied().unwrap_or(1)).collect();
        let mut part = || -> Result<Writer, Bad> { Ok(Writer(r.blob()?.to_vec())) };
        let (biome_packet, entity_packet) = (part()?, part()?);
        let mut block_properties = Writer::new();
        for c in 0..columns {
            let p = part()?;
            if c == column {
                block_properties = p;
            }
        }
        Ok(Self {
            protocol,
            blocks,
            air,
            water,
            frames,
            items,
            shield: names.get("shield").copied().unwrap_or(0),
            names,
            back,
            creative,
            biomes,
            item_packet,
            creative_packet,
            biome_packet,
            entity_packet,
            block_properties,
        })
    }
    pub fn block(&self, java_state: i32) -> u32 {
        self.blocks.get(java_state as usize).copied().unwrap_or(self.air)
    }
    pub fn item(&self, java_item: i32) -> Item {
        self.items.get(java_item as usize).copied().unwrap_or_default()
    }
    /// The number of an item with a Bedrock name.
    pub fn named(&self, name: &str) -> i16 {
        self.names.get(name).copied().unwrap_or(0)
    }
    pub fn name_of(&self, id: i16) -> Option<&str> {
        self.names.iter().find(|n| *n.1 == id).map(|n| n.0.as_str())
    }
    pub fn java_item(&self, id: i16, data: u32) -> Option<i32> {
        self.back.get(&(id, data)).or_else(|| self.back.get(&(id, 0))).copied()
    }
}
