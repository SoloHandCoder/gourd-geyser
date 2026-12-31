//! Tagged data. Java sends it big endian and without a name for the outermost value; Bedrock wants small numbers in few bytes.
use crate::io::{Bad, Reader, Writer};
use crate::java::JavaReader;

#[derive(Clone, Debug, PartialEq)]
pub enum Tag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Bytes(Vec<u8>),
    Text(String),
    List(Vec<Tag>),
    Map(Vec<(String, Tag)>),
    Ints(Vec<i32>),
    Longs(Vec<i64>),
}
/// Deeper data is refused, so nobody can make the plugin run out of stack.
const DEPTH: u32 = 128;

impl Tag {
    pub fn map() -> Self {
        Self::Map(vec![])
    }
    pub fn with(mut self, key: &str, value: impl Into<Tag>) -> Self {
        self.set(key, value);
        self
    }
    pub fn set(&mut self, key: &str, value: impl Into<Tag>) {
        if let Self::Map(m) = self {
            let value = value.into();
            match m.iter_mut().find(|e| e.0 == key) {
                Some(e) => e.1 = value,
                None => m.push((key.into(), value)),
            }
        }
    }
    pub fn get(&self, key: &str) -> Option<&Tag> {
        match self {
            Self::Map(m) => m.iter().find(|e| e.0 == key || e.0.strip_prefix("minecraft:") == Some(key)).map(|e| &e.1),
            _ => None,
        }
    }
    pub fn text(&self) -> Option<&str> {
        if let Self::Text(t) = self { Some(t) } else { None }
    }
    pub fn str(&self, key: &str) -> Option<&str> {
        self.get(key)?.text()
    }
    pub fn number(&self) -> Option<f64> {
        Some(match self {
            Self::Byte(n) => *n as f64,
            Self::Short(n) => *n as f64,
            Self::Int(n) => *n as f64,
            Self::Long(n) => *n as f64,
            Self::Float(n) => *n as f64,
            Self::Double(n) => *n,
            _ => return None,
        })
    }
    pub fn num(&self, key: &str) -> Option<f64> {
        self.get(key)?.number()
    }
    pub fn int(&self, key: &str) -> i32 {
        self.num(key).unwrap_or(0.0) as i32
    }
    pub fn list(&self) -> &[Tag] {
        if let Self::List(l) = self { l } else { &[] }
    }
    fn kind(&self) -> u8 {
        match self {
            Self::Byte(_) => 1,
            Self::Short(_) => 2,
            Self::Int(_) => 3,
            Self::Long(_) => 4,
            Self::Float(_) => 5,
            Self::Double(_) => 6,
            Self::Bytes(_) => 7,
            Self::Text(_) => 8,
            Self::List(_) => 9,
            Self::Map(_) => 10,
            Self::Ints(_) => 11,
            Self::Longs(_) => 12,
        }
    }

    /// `None` is Java's way to say that there is nothing.
    pub fn read_java(r: &mut JavaReader) -> Result<Option<Self>, Bad> {
        match r.u8()? {
            0 => Ok(None),
            kind => Self::read(r, kind, 0).map(Some),
        }
    }
    fn read(r: &mut JavaReader, kind: u8, depth: u32) -> Result<Self, Bad> {
        if depth > DEPTH {
            return Err("tags inside of each other without end");
        }
        let count = |r: &mut JavaReader, size: usize| -> Result<usize, Bad> {
            let n = r.i32()?.max(0) as usize;
            if n.saturating_mul(size) > r.left() { Err("a list in it is too long") } else { Ok(n) }
        };
        Ok(match kind {
            1 => Self::Byte(r.i8()?),
            2 => Self::Short(r.i16()?),
            3 => Self::Int(r.i32()?),
            4 => Self::Long(r.i64()?),
            5 => Self::Float(r.f32()?),
            6 => Self::Double(r.f64()?),
            7 => {
                let n = count(r, 1)?;
                Self::Bytes(r.take(n)?.to_vec())
            }
            8 => Self::Text(Self::read_text(r)?),
            9 => {
                let kind = r.u8()?;
                let n = count(r, if kind == 0 { 0 } else { 1 })?;
                if kind == 0 { Self::List(vec![]) } else { Self::List((0..n).map(|_| Self::read(r, kind, depth + 1)).collect::<Result<_, _>>()?) }
            }
            10 => {
                let mut m = vec![];
                loop {
                    let kind = r.u8()?;
                    if kind == 0 {
                        break Self::Map(m);
                    }
                    let name = Self::read_text(r)?;
                    m.push((name, Self::read(r, kind, depth + 1)?));
                }
            }
            11 => {
                let n = count(r, 4)?;
                Self::Ints((0..n).map(|_| r.i32()).collect::<Result<_, _>>()?)
            }
            12 => {
                let n = count(r, 8)?;
                Self::Longs((0..n).map(|_| r.i64()).collect::<Result<_, _>>()?)
            }
            _ => return Err("an unknown kind of tag"),
        })
    }
    /// Java's own form of UTF-8, which writes rare characters as two halves of three bytes.
    fn read_text(r: &mut JavaReader) -> Result<String, Bad> {
        let n = r.u16()? as usize;
        let b = r.take(n)?;
        if let Ok(s) = std::str::from_utf8(b) {
            return Ok(s.to_owned());
        }
        let mut units = vec![];
        let mut i = 0;
        while i < b.len() {
            let at = |k: usize| b.get(i + k).copied().unwrap_or(0) as u16 & 63;
            let (unit, size) = match b[i] {
                c @ 0..=0x7f => (c as u16, 1),
                c @ 0xc0..=0xdf => ((c as u16 & 31) << 6 | at(1), 2),
                c => ((c as u16 & 15) << 12 | at(1) << 6 | at(2), 3),
            };
            units.push(unit);
            i += size;
        }
        Ok(String::from_utf16_lossy(&units))
    }

    /// Reads the form that clients send.
    pub fn read_network(r: &mut Reader) -> Result<Self, Bad> {
        let kind = r.u8()?;
        if kind == 0 {
            return Ok(Self::map());
        }
        r.blob()?;
        Self::read_client(r, kind, 0)
    }
    fn read_client(r: &mut Reader, kind: u8, depth: u32) -> Result<Self, Bad> {
        if depth > DEPTH {
            return Err("tags inside of each other without end");
        }
        let count = |r: &mut Reader, size: usize| -> Result<usize, Bad> {
            let n = r.var()?.max(0) as usize;
            if n.saturating_mul(size) > r.left() { Err("a list in it is too long") } else { Ok(n) }
        };
        Ok(match kind {
            1 => Self::Byte(r.i8()?),
            2 => Self::Short(r.i16()?),
            3 => Self::Int(r.var()?),
            4 => Self::Long(r.var64()?),
            5 => Self::Float(r.f32()?),
            6 => Self::Double(r.f64()?),
            7 => {
                let n = count(r, 1)?;
                Self::Bytes(r.take(n)?.to_vec())
            }
            8 => Self::Text(r.str()?),
            9 => {
                let kind = r.u8()?;
                let n = count(r, (kind != 0) as usize)?;
                if kind == 0 {
                    Self::List(vec![])
                } else {
                    Self::List((0..n).map(|_| Self::read_client(r, kind, depth + 1)).collect::<Result<_, _>>()?)
                }
            }
            10 => {
                let mut m = vec![];
                loop {
                    let kind = r.u8()?;
                    if kind == 0 {
                        break Self::Map(m);
                    }
                    let name = r.str()?;
                    m.push((name, Self::read_client(r, kind, depth + 1)?));
                }
            }
            11 => {
                let n = count(r, 1)?;
                Self::Ints((0..n).map(|_| r.var()).collect::<Result<_, _>>()?)
            }
            12 => {
                let n = count(r, 1)?;
                Self::Longs((0..n).map(|_| r.var64()).collect::<Result<_, _>>()?)
            }
            _ => return Err("an unknown kind of tag"),
        })
    }

    /// The form in packets: names and lengths in few bytes, `Int` and `Long` as zigzag numbers.
    pub fn write_network(&self, w: &mut Writer) {
        w.u8(self.kind()).str("");
        self.write(w, true);
    }
    /// The form inside of items: little endian, everything in full length.
    pub fn write_little(&self, w: &mut Writer) {
        w.u8(self.kind()).u16(0);
        self.write(w, false);
    }
    fn write(&self, w: &mut Writer, network: bool) {
        let int = |w: &mut Writer, n: i32| {
            if network {
                w.var(n)
            } else {
                w.i32(n)
            };
        };
        let text = |w: &mut Writer, s: &str| match network {
            true => _ = w.str(s),
            false => {
                let mut end = s.len().min(65535);
                while !s.is_char_boundary(end) {
                    end -= 1;
                }
                w.u16(end as u16).bytes(&s.as_bytes()[..end]);
            }
        };
        match self {
            Self::Byte(n) => _ = w.i8(*n),
            Self::Short(n) => _ = w.i16(*n),
            Self::Int(n) => int(w, *n),
            Self::Long(n) => _ = if network { w.var64(*n) } else { w.i64(*n) },
            Self::Float(n) => _ = w.f32(*n),
            Self::Double(n) => _ = w.f64(*n),
            Self::Bytes(b) => {
                int(w, b.len() as i32);
                w.bytes(b);
            }
            Self::Text(s) => text(w, s),
            Self::List(l) => {
                // all entries need to be of one kind
                let kind = l.first().map_or(0, Self::kind);
                let same: Vec<&Tag> = l.iter().filter(|t| t.kind() == kind).collect();
                w.u8(kind);
                int(w, same.len() as i32);
                same.into_iter().for_each(|t| t.write(w, network));
            }
            Self::Map(m) => {
                for (k, v) in m {
                    w.u8(v.kind());
                    text(w, k);
                    v.write(w, network);
                }
                w.u8(0);
            }
            Self::Ints(l) => {
                int(w, l.len() as i32);
                l.iter().for_each(|n| int(w, *n));
            }
            Self::Longs(l) => {
                int(w, l.len() as i32);
                for n in l {
                    if network {
                        w.var64(*n)
                    } else {
                        w.i64(*n)
                    };
                }
            }
        }
    }
}
macro_rules! from {
    ($($t:ty => $k:ident $($m:ident)?,)*) => { $(impl From<$t> for Tag {
        fn from(v: $t) -> Self { Self::$k(v$(.$m())?) }
    })* };
}
from!(i8 => Byte, i16 => Short, i32 => Int, i64 => Long, f32 => Float, f64 => Double, &str => Text to_owned, String => Text, Vec<Tag> => List,);
impl From<bool> for Tag {
    fn from(v: bool) -> Self {
        Self::Byte(v as i8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_forms() {
        let java = [10, 1, 0, 1, b'a', 5, 9, 0, 1, b'l', 3, 0, 0, 0, 2, 0, 0, 0, 1, 255, 255, 255, 255, 8, 0, 1, b's', 0, 2, b'h', b'i', 0];
        let t = Tag::read_java(&mut JavaReader(&java)).unwrap().unwrap();
        assert_eq!(t, Tag::map().with("a", 5i8).with("l", vec![1.into(), (-1).into()]).with("s", "hi"));
        let (mut n, mut l) = (Writer::new(), Writer::new());
        t.write_network(&mut n);
        t.write_little(&mut l);
        assert_eq!(n.0, [10, 0, 1, 1, b'a', 5, 9, 1, b'l', 3, 4, 2, 1, 8, 1, b's', 2, b'h', b'i', 0]);
        assert_eq!(Tag::read_network(&mut Reader(&n.0)).unwrap(), t);
        let little = [10, 0, 0, 1, 1, 0, b'a', 5, 9, 1, 0, b'l', 3, 2, 0, 0, 0, 1, 0, 0, 0, 255, 255, 255, 255, 8, 1, 0, b's', 2, 0, b'h', b'i', 0];
        assert_eq!(l.0, little);
    }
    #[test]
    fn nonsense() {
        assert!(Tag::read_java(&mut JavaReader(&[9, 9, 0, 0, 0, 1].repeat(100_000))).is_err());
        assert!(Tag::read_java(&mut JavaReader(&[&[9u8][..], &[9, 0, 0, 0, 1].repeat(100_000)].concat())).is_err());
        assert!(Tag::read_java(&mut JavaReader(&[12, 127, 255, 255, 255])).is_err());
    }
}
