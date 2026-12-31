//! Maps in the hand or on the wall.
use super::Game;
use crate::ids;
use crate::io::{Bad, Reader, Writer};
use crate::java::JavaReader;
use crate::session::Session;
use std::collections::HashMap;

/// Colors of the ground from Java's number 4 on. Each stands for four shades.
const COLORS: &[u32] = &[
    0x7FB238, 0xF7E9A3, 0xC7C7C7, 0xFF0000, 0xA0A0FF, 0xA7A7A7, 0x007C00, 0xFFFFFF, 0xA4A8B8, 0x976D4D, 0x707070, 0x4040FF, 0x8F7748, 0xFFFCF5,
    0xD87F33, 0xB24CD8, 0x6699D8, 0xE5E533, 0x7FCC19, 0xF27FA5, 0x4C4C4C, 0x999999, 0x4C7F99, 0x7F3FB2, 0x334CB2, 0x664C33, 0x667F33, 0x993333,
    0x191919, 0xFAEE4D, 0x5CDBD5, 0x4A80FF, 0x00D93A, 0x815631, 0x700200, 0xD1B1A1, 0x9F5224, 0x95576C, 0x706C8A, 0xBA8524, 0x677535, 0xA04D4E,
    0x392923, 0x876B62, 0x575C5C, 0x7A4958, 0x4C3E5C, 0x4C3223, 0x4C522A, 0x8E3C2E, 0x251610, 0xBD3031, 0x943F61, 0x5C191D, 0x167E86, 0x3A8E8C,
    0x562C3E, 0x14B485, 0x646464, 0xD8AF93, 0x7FA796,
];
const SIDE: usize = 128;
struct Map {
    scale: u8,
    locked: bool,
    dimension: i32,
    /// Java's numbers of the colors.
    canvas: Vec<u8>,
    /// icon, turn, x, y, color
    marks: Vec<(u8, u8, u8, u8, i32)>,
}
#[derive(Default)]
pub struct Maps(HashMap<i32, Map>);
/// With red in the lowest byte.
fn color(n: u8) -> u32 {
    let Some(c) = (n as usize / 4).checked_sub(1).and_then(|i| COLORS.get(i)) else { return 0 };
    let light = [180, 220, 255, 135][n as usize % 4];
    let part = |shift: u32| (c >> shift & 255) * light / 255;
    0xFF << 24 | part(0) << 16 | part(8) << 8 | part(16)
}
impl Map {
    fn write(&self, id: i32, (x, y, w, h): (usize, usize, usize, usize)) -> Writer {
        let mut o = Writer::new();
        o.var64(id as i64).u8(self.dimension as u8).bool(self.locked).block([0; 3]);
        o.bool(true).uvar(1).var64(id as i64);
        o.bool(true).u8(self.scale);
        o.bool(true).uvar(self.marks.len() as u32);
        for i in 0..self.marks.len() {
            // every mark belongs to an entity, or it isn't shown
            o.i32(0).bool(true).var64(i as i64).bool(false);
        }
        o.bool(true).uvar(self.marks.len() as u32);
        for (icon, turn, x, y, color) in &self.marks {
            o.u8(*icon).u8(*turn).u8(*x).u8(*y).str("").i32(*color);
        }
        if w * h == 0 {
            [0; 5].iter().for_each(|_| _ = o.bool(false));
            return o;
        }
        for n in [w, h, x, y] {
            o.bool(true).var(n as i32);
        }
        o.bool(true).uvar((w * h) as u32);
        for row in y..y + h {
            for c in &self.canvas[row * SIDE + x..row * SIDE + x + w] {
                o.u32(color(*c));
            }
        }
        o
    }
}
impl Game {
    pub fn map(&mut self, s: &mut Session, r: &mut JavaReader) -> Result<(), Bad> {
        let java = s.java.clone();
        let (id, scale, locked) = (r.varint()?, r.u8()?, r.bool()?);
        let marks = r.opt(|r| {
            let mut list = vec![];
            for _ in 0..r.count(5)? {
                let (kind, x, y, turn) = (r.varint()?, r.u8()?, r.u8()?, r.u8()?);
                r.opt(|r| java.read_text(r))?;
                if let Some((icon, color)) = java.map_marks.get(kind as usize).and_then(|k| java.tables.markers.get(k)) {
                    list.push((*icon, turn & 15, x, y, *color));
                }
            }
            Ok(list)
        })?;
        if self.maps.0.len() > 50 && !self.maps.0.contains_key(&id) {
            self.maps.0.clear();
        }
        let map = self.maps.0.entry(id).or_insert_with(|| Map { scale, locked, dimension: self.dim.id, canvas: vec![0; SIDE * SIDE], marks: vec![] });
        (map.scale, map.locked, map.dimension) = (scale, locked, self.dim.id);
        if let Some(m) = marks {
            map.marks = m;
        }
        let w = r.u8()? as usize;
        let mut part = (0, 0, 0, 0);
        if w > 0 {
            let (h, x, y) = (r.u8()? as usize, r.u8()? as usize, r.u8()? as usize);
            let n = r.count(1)?;
            let bytes = r.take(n)?;
            if x + w > SIDE || y + h > SIDE || bytes.len() < w * h {
                return Err("a part of a map that doesn't fit");
            }
            for (i, row) in bytes.chunks(w).take(h).enumerate() {
                map.canvas[(y + i) * SIDE + x..][..w].copy_from_slice(row);
            }
            part = (x, y, w, h);
        }
        let out = map.write(id, part);
        s.send(ids::ClientboundMapItemData, &out);
        Ok(())
    }
    /// The client has a map that it knows nothing about.
    pub fn wants_map(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        let id = r.var64()? as i32;
        if let Some(m) = self.maps.0.get(&id) {
            s.send(ids::ClientboundMapItemData, &m.write(id, (0, 0, SIDE, SIDE)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        // grass in its darker and its brightest shade
        assert_eq!((color(4), color(6)), (0xFF277D59, 0xFF38B27F));
        assert_eq!((color(0), color(255)), (0, 0));
        assert_eq!(COLORS.len(), 61);
    }
}
