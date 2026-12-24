//! Numbers and texts the way Bedrock writes them: little endian, and small numbers in few bytes.

/// What is wrong with some received bytes.
pub type Bad = &'static str;
const SHORT: Bad = "it ends too early";

#[derive(Clone, Copy, Debug)]
pub struct Reader<'a>(pub &'a [u8]);
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Writer(pub Vec<u8>);

macro_rules! numbers {
    ($($name:ident $be:ident $t:ident,)*) => {
        impl Reader<'_> {
            $(pub fn $name(&mut self) -> Result<$t, Bad> {
                Ok($t::from_le_bytes(self.take(size_of::<$t>())?.try_into().map_err(|_| SHORT)?))
            }
            pub fn $be(&mut self) -> Result<$t, Bad> {
                Ok($t::from_be_bytes(self.take(size_of::<$t>())?.try_into().map_err(|_| SHORT)?))
            })*
        }
        impl Writer {
            $(pub fn $name(&mut self, v: $t) -> &mut Self {
                self.bytes(&v.to_le_bytes())
            }
            pub fn $be(&mut self, v: $t) -> &mut Self {
                self.bytes(&v.to_be_bytes())
            })*
        }
    };
}
numbers!(u8 u8_be u8, i8 i8_be i8, u16 u16_be u16, i16 i16_be i16, u32 u32_be u32, i32 i32_be i32, u64 u64_be u64, i64 i64_be i64,
    f32 f32_be f32, f64 f64_be f64, u128 u128_be u128,);

impl<'a> Reader<'a> {
    pub fn take(&mut self, n: usize) -> Result<&'a [u8], Bad> {
        let (a, b) = self.0.split_at_checked(n).ok_or(SHORT)?;
        self.0 = b;
        Ok(a)
    }
    pub fn left(&self) -> usize {
        self.0.len()
    }
    pub fn bool(&mut self) -> Result<bool, Bad> {
        Ok(self.u8()? != 0)
    }
    /// A number from 0 up in one to ten bytes.
    pub fn uvar64(&mut self) -> Result<u64, Bad> {
        let mut v = 0u64;
        for i in 0..10 {
            let b = self.u8()?;
            v |= ((b & 127) as u64) << (7 * i);
            if b < 128 {
                return Ok(v);
            }
        }
        Err("a number in it is too long")
    }
    pub fn uvar(&mut self) -> Result<u32, Bad> {
        let mut v = 0u32;
        for i in 0..5 {
            let b = self.u8()?;
            v |= ((b & 127) as u32).wrapping_shl(7 * i);
            if b < 128 {
                return Ok(v);
            }
        }
        Err("a number in it is too long")
    }
    pub fn var(&mut self) -> Result<i32, Bad> {
        let v = self.uvar()?;
        Ok((v >> 1) as i32 ^ -((v & 1) as i32))
    }
    pub fn var64(&mut self) -> Result<i64, Bad> {
        let v = self.uvar64()?;
        Ok((v >> 1) as i64 ^ -((v & 1) as i64))
    }
    /// The length of a list whose entries have at least `min` bytes each, so nobody can order a list that doesn't fit the packet.
    pub fn count(&mut self, min: usize) -> Result<usize, Bad> {
        let n = self.uvar()? as usize;
        if n.saturating_mul(min.max(1)) > self.0.len() { Err("a list in it is too long") } else { Ok(n) }
    }
    pub fn blob(&mut self) -> Result<&'a [u8], Bad> {
        let n = self.uvar()? as usize;
        self.take(n)
    }
    pub fn str(&mut self) -> Result<String, Bad> {
        Ok(String::from_utf8_lossy(self.blob()?).into_owned())
    }
    pub fn vec3(&mut self) -> Result<[f32; 3], Bad> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    pub fn vec2(&mut self) -> Result<[f32; 2], Bad> {
        Ok([self.f32()?, self.f32()?])
    }
    pub fn block(&mut self) -> Result<[i32; 3], Bad> {
        Ok([self.var()?, self.var()?, self.var()?])
    }
    pub fn uuid(&mut self) -> Result<u128, Bad> {
        Ok((self.u64()? as u128) << 64 | self.u64()? as u128)
    }
}
impl Writer {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.0.extend_from_slice(b);
        self
    }
    pub fn bool(&mut self, v: bool) -> &mut Self {
        self.u8(v as u8)
    }
    pub fn uvar64(&mut self, mut v: u64) -> &mut Self {
        while v > 127 {
            self.0.push(v as u8 | 128);
            v >>= 7;
        }
        self.0.push(v as u8);
        self
    }
    pub fn uvar(&mut self, v: u32) -> &mut Self {
        self.uvar64(v as u64)
    }
    pub fn var(&mut self, v: i32) -> &mut Self {
        self.uvar(((v << 1) ^ (v >> 31)) as u32)
    }
    pub fn var64(&mut self, v: i64) -> &mut Self {
        self.uvar64(((v << 1) ^ (v >> 63)) as u64)
    }
    pub fn blob(&mut self, b: &[u8]) -> &mut Self {
        self.uvar(b.len() as u32).bytes(b)
    }
    pub fn str(&mut self, s: &str) -> &mut Self {
        self.blob(s.as_bytes())
    }
    pub fn vec3(&mut self, v: [f32; 3]) -> &mut Self {
        self.f32(v[0]).f32(v[1]).f32(v[2])
    }
    pub fn vec2(&mut self, v: [f32; 2]) -> &mut Self {
        self.f32(v[0]).f32(v[1])
    }
    pub fn block(&mut self, v: [i32; 3]) -> &mut Self {
        self.var(v[0]).var(v[1]).var(v[2])
    }
    pub fn uuid(&mut self, v: u128) -> &mut Self {
        self.u64((v >> 64) as u64).u64(v as u64)
    }
    /// One if there is something, and then the thing.
    pub fn opt<T>(&mut self, v: Option<T>, f: impl FnOnce(&mut Self, T)) -> &mut Self {
        self.bool(v.is_some());
        if let Some(v) = v {
            f(self, v);
        }
        self
    }
    pub fn list<T>(&mut self, l: impl ExactSizeIterator<Item = T>, mut f: impl FnMut(&mut Self, T)) -> &mut Self {
        self.uvar(l.len() as u32);
        l.for_each(|v| f(self, v));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_have_the_documented_bytes() {
        let mut w = Writer::new();
        w.var(-1).var(1).var(-2).uvar(300).var64(i64::MIN).i16(-2).str("hé").vec2([1.0, 0.0]);
        let b = [1, 2, 3, 0xac, 2, 255, 255, 255, 255, 255, 255, 255, 255, 255, 1, 0xfe, 0xff, 3, b'h', 0xc3, 0xa9, 0, 0, 0x80, 0x3f, 0, 0, 0, 0];
        assert_eq!(w.0, b);
        let mut r = Reader(&w.0);
        assert_eq!((r.var(), r.var(), r.var(), r.uvar(), r.var64(), r.i16()), (Ok(-1), Ok(1), Ok(-2), Ok(300), Ok(i64::MIN), Ok(-2)));
        assert_eq!((r.str().unwrap().as_str(), r.vec2(), r.left()), ("hé", Ok([1.0, 0.0]), 0));
    }
    #[test]
    fn broken_numbers_are_errors() {
        assert!(Reader(&[255; 20]).uvar().is_err() && Reader(&[255; 20]).uvar64().is_err() && Reader(&[128]).uvar().is_err());
        assert!(Reader(&[255, 255, 3]).blob().is_err() && Reader(&[200, 1, 0]).count(1).is_err() && Reader(&[]).u8().is_err());
    }
}
