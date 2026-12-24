//! The chunks: Java's form is read and kept, and written again the way Bedrock wants it.
use super::{Dimension, Game, tiles};
use crate::ids;
use crate::io::{Bad, Writer};
use crate::java::{Java, JavaReader};
use crate::nbt::Tag;
use crate::session::Session;
use std::collections::HashMap;

/// 16×16×16 blocks or 4×4×4 biomes: a list of the kinds in it, and for each place its number in the list.
#[derive(Clone, Debug, Default)]
pub struct Palette {
    kinds: Vec<u16>,
    bits: u8,
    data: Box<[u8]>,
}
impl Palette {
    /// `size` places. Java uses at least `min` bits for each of them, and no list at all with more than `max`.
    fn read(r: &mut JavaReader, size: usize, min: u8, max: u8) -> Result<Self, Bad> {
        let bits = r.u8()?;
        if bits == 0 {
            return Ok(Self { kinds: vec![r.varint()? as u16], ..Self::default() });
        }
        if bits > 16 {
            return Err("a chunk in it has too many kinds of blocks");
        }
        let mut kinds = vec![];
        if bits <= max {
            for _ in 0..r.count(1)? {
                kinds.push(r.varint()? as u16);
            }
        }
        let bits = bits.max(min);
        let longs = size.div_ceil(64 / bits as usize);
        Ok(Self { kinds, bits, data: r.take(longs * 8)?.into() })
    }
    fn index(&self, i: usize) -> usize {
        if self.bits == 0 {
            return 0;
        }
        let per = 64 / self.bits as usize;
        let at = i / per * 8;
        let long = u64::from_be_bytes(self.data[at..at + 8].try_into().unwrap_or_default());
        (long >> (i % per * self.bits as usize)) as usize & ((1 << self.bits) - 1)
    }
    fn get(&self, i: usize) -> u16 {
        let n = self.index(i);
        if self.kinds.is_empty() { n as u16 } else { self.kinds.get(n).copied().unwrap_or(0) }
    }
}
#[derive(Clone, Debug, Default)]
pub struct Chunk {
    sections: Vec<Palette>,
    /// What changed since the chunk came, by section and place.
    changes: HashMap<(u8, u16), u16>,
    /// Data of chests, signs and so on, as Java sent it.
    pub tiles: HashMap<[i32; 3], (i32, Option<Tag>)>,
}
fn place(x: i32, y: i32, z: i32) -> u16 {
    ((y & 15) << 8 | (z & 15) << 4 | x & 15) as u16
}

/// Writes 4096 numbers for Bedrock: `at` gives the number for x, y, z as an index into `kinds`.
fn storage(w: &mut Writer, kinds: &[u32], at: impl Fn(usize) -> usize) {
    if let [one] = kinds {
        w.u8(1).var(*one as i32);
        return;
    }
    let need = usize::BITS - (kinds.len() - 1).leading_zeros();
    let bits = [1, 2, 3, 4, 5, 6, 8, 16].into_iter().find(|b| *b >= need).unwrap_or(16) as usize;
    w.u8((bits << 1 | 1) as u8);
    let per = 32 / bits;
    let mut word = 0u32;
    // Bedrock counts y first, then z, then x
    for i in 0..4096usize {
        word |= (at(i) as u32) << (i % per * bits);
        if i % per == per - 1 || i == 4095 {
            w.u32(word);
            word = 0;
        }
    }
    w.var(kinds.len() as i32);
    kinds.iter().for_each(|k| _ = w.var(*k as i32));
}
/// Bedrock's place in a section -> Java's place.
const fn turn(i: usize) -> usize {
    (i & 15) << 8 | (i >> 4 & 15) << 4 | i >> 8
}

impl Chunk {
    pub fn read(dim: &Dimension, r: &mut JavaReader) -> Result<(Self, Vec<Palette>), Bad> {
        let n = r.count(1)?;
        let mut d = JavaReader(r.take(n)?);
        let (mut chunk, mut biomes) = (Self::default(), vec![]);
        for _ in 0..dim.java_height / 16 {
            let _counts = (d.i16()?, d.i16()?);
            chunk.sections.push(Palette::read(&mut d, 4096, 4, 8)?);
            biomes.push(Palette::read(&mut d, 64, 1, 3)?);
        }
        Ok((chunk, biomes))
    }
    fn get(&self, section: usize, i: u16) -> u16 {
        self.changes.get(&(section as u8, i)).copied().unwrap_or_else(|| self.sections.get(section).map_or(0, |s| s.get(i as usize)))
    }
}
impl Game {
    /// The Java state of the block at a position.
    pub fn block(&self, [x, y, z]: [i32; 3]) -> i32 {
        let Some(c) = self.chunks.get(&(x >> 4, z >> 4)) else { return 0 };
        let up = y - self.dim.min;
        if up < 0 { 0 } else { c.get((up >> 4) as usize, place(x, y, z)) as i32 }
    }
    pub fn level_chunk(&mut self, s: &mut Session, r: &mut JavaReader) -> Result<(), Bad> {
        let (x, z) = (r.i32()?, r.i32()?);
        for _ in 0..r.count(2)? {
            r.varint()?;
            let n = r.count(8)?;
            r.take(n * 8)?;
        }
        let (mut chunk, biomes) = Chunk::read(&self.dim, r)?;
        for _ in 0..r.count(4)? {
            let xz = r.u8()? as i32;
            let y = r.i16()? as i32;
            let kind = r.varint()?;
            chunk.tiles.insert([x * 16 + (xz >> 4), y, z * 16 + (xz & 15)], (kind, Tag::read_java(r)?));
        }
        let mut data = Writer::new();
        let count = self.write_blocks(&s.java, &chunk, &mut data);
        self.write_biomes(&biomes, &mut data);
        data.u8(0);
        self.write_tiles(&s.java, (x, z), &chunk, &mut data);
        self.chunks.insert((x, z), chunk);
        self.send_chunk(s, x, z, count, &data);
        self.pictures_in(s, x, z);
        Ok(())
    }
    pub fn send_chunk(&self, s: &mut Session, x: i32, z: i32, sections: u32, data: &Writer) {
        let mut w = Writer::new();
        // no limit of sections, and the data isn't in the client's cache
        w.var(x).var(z).var(self.dim.id).uvar(sections).bool(false).bool(false).uvar(0).blob(&data.0);
        if s.protocol >= crate::versions::V26_60 {
            w.bool(false);
        }
        s.send(ids::LevelChunk, &w);
    }
    /// Writes the sections up to the highest one that isn't empty, and says how many.
    fn write_blocks(&self, java: &Java, c: &Chunk, w: &mut Writer) -> u32 {
        let air = |s: &Palette| s.bits == 0 && java.state(s.kinds[0] as i32).is_none_or(|s| s.air);
        let shown = c.sections.len().min((self.dim.height / 16) as usize);
        let count = c.sections[..shown].iter().rposition(|s| !air(s)).map_or(0, |i| i + 1);
        for (i, s) in c.sections[..count].iter().enumerate() {
            let mut own = vec![];
            let kinds = if s.kinds.is_empty() {
                // Java didn't make a list, because there would be too much in it
                let mut places = HashMap::new();
                let list: Vec<u16> = (0..4096)
                    .map(|i| {
                        let k = s.get(i);
                        *places.entry(k).or_insert_with(|| (own.push(k), own.len() as u16 - 1).1)
                    })
                    .collect();
                let shown: Vec<u32> = own.iter().map(|k| self.data.block(*k as i32)).collect();
                w.u8(9).u8(1).i8((self.dim.min / 16) as i8 + i as i8);
                storage(w, &shown, |i| list[turn(i)] as usize);
                continue;
            } else {
                &s.kinds
            };
            let wet: Vec<bool> = kinds.iter().map(|k| java.state(*k as i32).is_some_and(|s| s.wet)).collect();
            let shown: Vec<u32> = kinds.iter().map(|k| self.data.block(*k as i32)).collect();
            let last = shown.len() - 1;
            let layers = if wet.contains(&true) { 2 } else { 1 };
            w.u8(9).u8(layers).i8((self.dim.min / 16) as i8 + i as i8);
            storage(w, &shown, |i| s.index(turn(i)).min(last));
            if layers == 2 {
                match last {
                    0 => storage(w, &[self.data.water], |_| 0),
                    _ => storage(w, &[self.data.air, self.data.water], |i| wet[s.index(turn(i)).min(last)] as usize),
                }
            }
        }
        count as u32
    }
    fn write_biomes(&self, all: &[Palette], w: &mut Writer) {
        let biome = |n: u16| self.data.biomes.get(n as usize).copied().unwrap_or(1) as u32;
        let mut before: Option<(Vec<u32>, Box<[u8]>)> = None;
        for i in 0..(self.dim.height / 16) as usize {
            let s = all.get(i).cloned().unwrap_or_else(|| Palette { kinds: vec![0], ..Palette::default() });
            let kinds: Vec<u32> = match s.kinds.is_empty() {
                true => (0..self.data.biomes.len().min(1 << s.bits)).map(|n| biome(n as u16)).collect(),
                false => s.kinds.iter().map(|k| biome(*k)).collect(),
            };
            let now = (kinds, s.data.clone());
            if before.as_ref() == Some(&now) {
                w.u8(0xff);
                continue;
            }
            let last = now.0.len() - 1;
            storage(w, &now.0, |i| {
                let (x, z, y) = (i >> 8, i >> 4 & 15, i & 15);
                s.index((y >> 2) << 4 | (z >> 2) << 2 | x >> 2).min(last)
            });
            before = Some(now);
        }
    }
    fn write_tiles(&self, java: &Java, (cx, cz): (i32, i32), c: &Chunk, w: &mut Writer) {
        let state = |[x, y, z]: [i32; 3]| {
            let up = y - self.dim.min;
            java.state(c.get((up.max(0) >> 4) as usize, place(x, y, z)) as i32)
        };
        for (pos, (kind, nbt)) in &c.tiles {
            let tag = state(*pos).and_then(|s| tiles::tag(java, &self.data, s, *pos, Java::name(&java.block_entities, *kind), nbt.as_ref()));
            if let Some(t) = tag {
                t.write_network(w);
            }
        }
        // some blocks have such data only in Bedrock
        for (i, s) in c.sections.iter().enumerate() {
            let special: Vec<bool> = s.kinds.iter().map(|k| java.state(*k as i32).is_some_and(tiles::only_in_bedrock)).collect();
            if !special.contains(&true) {
                continue;
            }
            for at in 0..4096usize {
                if special.get(s.index(at)) == Some(&true) {
                    let pos = [cx * 16 + (at & 15) as i32, self.dim.min + (i * 16) as i32 + (at >> 8) as i32, cz * 16 + (at >> 4 & 15) as i32];
                    if let Some(t) = state(pos).and_then(|s| tiles::tag(java, &self.data, s, pos, "", None)) {
                        t.write_network(w);
                    }
                }
            }
        }
    }
    /// A chunk with nothing in it. The client needs chunks around itself before it leaves its loading screen.
    pub fn send_empty_chunk(&self, s: &mut Session, x: i32, z: i32) {
        let mut data = Writer::new();
        data.u8(1).var(self.data.biomes.first().copied().unwrap_or(1) as i32);
        data.bytes(&vec![0xff; (self.dim.height / 16) as usize - 1]).u8(0);
        self.send_chunk(s, x, z, 0, &data);
    }

    pub fn update_block(&self, s: &mut Session, pos: [i32; 3], block: u32, layer: u32) {
        // show it, tell the neighbors, at once
        s.send(ids::UpdateBlock, Writer::new().block(pos).uvar(block).uvar(0b1011).uvar(layer));
    }
    /// Sends the block at a place again, because the client may believe something else.
    pub fn resend_block(&self, s: &mut Session, pos: [i32; 3]) {
        let n = self.block(pos);
        self.update_block(s, pos, self.data.block(n), 0);
        let wet = s.java.state(n).is_some_and(|b| b.wet);
        self.update_block(s, pos, if wet { self.data.water } else { self.data.air }, 1);
        self.send_tile(s, pos);
    }
    pub fn set_block(&mut self, s: &mut Session, pos: [i32; 3], now: i32) {
        let old = self.block(pos);
        let up = pos[1] - self.dim.min;
        let Some(c) = self.chunks.get_mut(&(pos[0] >> 4, pos[2] >> 4)) else { return };
        if up < 0 || (up >> 4) as usize >= c.sections.len() {
            return;
        }
        c.changes.insert(((up >> 4) as u8, place(pos[0], pos[1], pos[2])), now as u16);
        let java = s.java.clone();
        let (was, is) = (java.state(old), java.state(now));
        if was.map(|b| &b.name) != is.map(|b| &b.name) {
            c.tiles.remove(&pos);
        }
        self.block_changed(pos);
        if was.map(|b| &b.name) != is.map(|b| &b.name) && is.is_some_and(|b| !b.air) && self.placed_here(s.now, pos) {
            // Java's server only plays it to the others
            self.place_sound(s, pos, now);
        }
        self.update_block(s, pos, self.data.block(now), 0);
        let wet = |b: Option<&crate::java::State>| b.is_some_and(|b| b.wet);
        if wet(was) != wet(is) {
            self.update_block(s, pos, if wet(is) { self.data.water } else { self.data.air }, 1);
        }
        // what depends on the state, such as the two halves of a chest
        if is.is_some_and(|b| tiles::only_in_bedrock(b) || b.name.ends_with("chest")) {
            self.send_tile(s, pos);
        }
    }
    /// If the block at a place has more data than its state.
    pub fn tile_at(&self, pos: [i32; 3]) -> bool {
        self.chunks.get(&(pos[0] >> 4, pos[2] >> 4)).is_some_and(|c| c.tiles.contains_key(&pos))
    }
    pub fn send_tile(&self, s: &mut Session, pos: [i32; 3]) {
        let java = s.java.clone();
        let Some(state) = java.state(self.block(pos)) else { return };
        let known = self.chunks.get(&(pos[0] >> 4, pos[2] >> 4)).and_then(|c| c.tiles.get(&pos));
        if known.is_none() && !tiles::only_in_bedrock(state) {
            return;
        }
        let (kind, nbt) = known.map_or(("", None), |(k, n)| (Java::name(&java.block_entities, *k), n.as_ref()));
        if let Some(t) = tiles::tag(&java, &self.data, state, pos, kind, nbt) {
            let mut w = Writer::new();
            t.write_network(w.block(pos));
            s.send(ids::BlockEntityData, &w);
        }
    }
    pub fn section_update(&mut self, s: &mut Session, r: &mut JavaReader) -> Result<(), Bad> {
        let at = r.i64()?;
        let (cx, cy, cz) = ((at >> 42) as i32, (at << 44 >> 44) as i32, (at << 22 >> 42) as i32);
        for _ in 0..r.count(1)? {
            let v = r.varlong()?;
            let i = v as i32 & 4095;
            self.set_block(s, [cx * 16 + (i >> 8), cy * 16 + (i & 15), cz * 16 + (i >> 4 & 15)], (v >> 12) as i32);
        }
        Ok(())
    }
    pub fn tile_update(&mut self, s: &mut Session, r: &mut JavaReader) -> Result<(), Bad> {
        let (pos, kind, nbt) = (r.pos()?, r.varint()?, Tag::read_java(r)?);
        if let Some(c) = self.chunks.get_mut(&(pos[0] >> 4, pos[2] >> 4)) {
            c.tiles.insert(pos, (kind, nbt));
            self.send_tile(s, pos);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_turned() {
        // Java: 5 bits for 3 kinds. The block at x = 1, y = 2, z = 3 is number 2.
        let i = place(1, 2, 3) as usize;
        let mut longs = vec![0u64; 4096usize.div_ceil(12)];
        longs[i / 12] |= 2 << (i % 12 * 5);
        let mut bytes = vec![5, 3, 10, 11, 12];
        longs.iter().for_each(|l| bytes.extend(l.to_be_bytes()));
        let mut r = JavaReader(&bytes);
        let p = Palette::read(&mut r, 4096, 4, 8).unwrap();
        assert_eq!((r.left(), p.get(i), p.get(0)), (0, 12, 10));
        let mut w = Writer::new();
        storage(&mut w, &[100, 101, 102], |i| p.index(turn(i)));
        // two bits for each, 16 in a word; the place is x << 8 | z << 4 | y
        let at = 1 << 8 | 3 << 4 | 2;
        assert_eq!((w.0[0], w.0.len()), (2 << 1 | 1, 1 + 1024 + 1 + 2 * 3));
        let words: Vec<u32> = w.0[1..1025].chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        assert_eq!(words.iter().enumerate().filter(|w| *w.1 != 0).collect::<Vec<_>>(), [(at / 16, &(2 << (at % 16 * 2)))]);
        assert_eq!(w.0[1025..], [6, 200, 1, 202, 1, 204, 1]);
        assert!(Palette::read(&mut JavaReader(&[99, 1, 1]), 4096, 4, 8).is_err());
        assert!(Palette::read(&mut JavaReader(&[4, 1, 1, 0, 0]), 4096, 4, 8).is_err());
    }
}
