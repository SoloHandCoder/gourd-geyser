//! Bedrock's way of writing numbers. Panics with a message if a packet is too short: in a test that's what we want.
use std::fmt::Debug;

#[derive(Clone)]
pub struct In<'a> {
    pub all: &'a [u8],
    pub at: usize,
}
impl<'a> In<'a> {
    pub fn new(all: &'a [u8]) -> Self {
        Self { all, at: 0 }
    }
    pub fn rest(&self) -> &'a [u8] {
        &self.all[self.at..]
    }
    pub fn raw(&mut self, n: usize) -> &'a [u8] {
        assert!(
            self.at + n <= self.all.len(),
            "wanted {n} bytes at {} of {}: {:02x?}",
            self.at,
            self.all.len(),
            &self.all[..self.all.len().min(200)]
        );
        self.at += n;
        &self.all[self.at - n..self.at]
    }
    pub fn byte(&mut self) -> u8 {
        self.raw(1)[0]
    }
    pub fn yes(&mut self) -> bool {
        match self.byte() {
            0 => false,
            1 => true,
            b => panic!("a bool is {b} at {} of {:02x?}", self.at - 1, &self.all[..self.all.len().min(200)]),
        }
    }
    pub fn short(&mut self) -> i16 {
        i16::from_le_bytes(self.raw(2).try_into().unwrap())
    }
    pub fn int(&mut self) -> i32 {
        i32::from_le_bytes(self.raw(4).try_into().unwrap())
    }
    pub fn big_int(&mut self) -> i32 {
        i32::from_be_bytes(self.raw(4).try_into().unwrap())
    }
    pub fn long(&mut self) -> i64 {
        i64::from_le_bytes(self.raw(8).try_into().unwrap())
    }
    pub fn float(&mut self) -> f32 {
        f32::from_bits(self.int() as u32)
    }
    pub fn floats<const N: usize>(&mut self) -> [f32; N] {
        std::array::from_fn(|_| self.float())
    }
    /// Unsigned varint.
    pub fn num(&mut self) -> u64 {
        let (mut value, mut shift) = (0u64, 0);
        loop {
            let b = self.byte() as u64;
            value += (b % 128) << shift;
            if b < 128 {
                return value;
            }
            shift += 7;
            assert!(shift < 70, "a varint is too long");
        }
    }
    /// Signed varint, zigzag.
    pub fn zig(&mut self) -> i64 {
        let n = self.num();
        if n % 2 == 0 { (n / 2) as i64 } else { -((n / 2) as i64) - 1 }
    }
    pub fn blob(&mut self) -> &'a [u8] {
        let n = self.num() as usize;
        self.raw(n)
    }
    pub fn text(&mut self) -> String {
        String::from_utf8(self.blob().to_vec()).expect("UTF-8")
    }
    pub fn many<T>(&mut self, mut f: impl FnMut(&mut Self) -> T) -> Vec<T> {
        (0..self.num()).map(|_| f(self)).collect()
    }
    pub fn maybe<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> Option<T> {
        self.yes().then(|| f(self))
    }
    pub fn is<T: PartialEq + Debug>(&mut self, f: impl FnOnce(&mut Self) -> T, want: T) {
        let at = self.at;
        assert_eq!(f(self), want, "at byte {at}");
    }
    pub fn end(&self) {
        assert!(self.at == self.all.len(), "{} bytes are left: {:02x?}", self.all.len() - self.at, &self.rest()[..self.rest().len().min(100)]);
    }
}

#[derive(Default, Clone)]
pub struct Out(pub Vec<u8>);
impl Out {
    pub fn raw(mut self, b: &[u8]) -> Self {
        self.0.extend(b);
        self
    }
    pub fn byte(self, b: u8) -> Self {
        self.raw(&[b])
    }
    pub fn yes(self, b: bool) -> Self {
        self.byte(b as u8)
    }
    pub fn int(self, v: i32) -> Self {
        self.raw(&v.to_le_bytes())
    }
    pub fn long(self, v: i64) -> Self {
        self.raw(&v.to_le_bytes())
    }
    pub fn float(self, v: f32) -> Self {
        self.raw(&v.to_le_bytes())
    }
    pub fn floats(self, v: &[f32]) -> Self {
        v.iter().fold(self, |s, f| s.float(*f))
    }
    pub fn num(mut self, mut v: u64) -> Self {
        loop {
            let low = (v % 128) as u8;
            v /= 128;
            if v == 0 {
                return self.byte(low);
            }
            self = self.byte(low + 128);
        }
    }
    pub fn zig(self, v: i64) -> Self {
        self.num(if v >= 0 { v as u64 * 2 } else { (-(v + 1)) as u64 * 2 + 1 })
    }
    pub fn blob(self, b: &[u8]) -> Self {
        self.num(b.len() as u64).raw(b)
    }
    pub fn text(self, s: &str) -> Self {
        self.blob(s.as_bytes())
    }
}
