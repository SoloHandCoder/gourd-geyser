//! STUN messages: with them, a client finds out which address works (this is called ICE).
use crate::io::{Bad, Reader, Writer};
use hmac::{Hmac, KeyInit, Mac};
use std::net::{IpAddr, SocketAddr};

const COOKIE: u32 = 0x2112_a442;

pub fn is_stun(b: &[u8]) -> bool {
    b.len() >= 20 && b[0] < 4 && b[4..8] == COOKIE.to_be_bytes()
}
/// A question whether this address works.
pub struct Request<'a> {
    all: &'a [u8],
    /// Where the signature stands.
    signature: Option<usize>,
    /// Names of the connection: ours, and the one of the client.
    pub to: &'a str,
    /// The client decided to use this address.
    pub chosen: bool,
}
impl<'a> Request<'a> {
    pub fn read(b: &'a [u8]) -> Result<Self, Bad> {
        let mut r = Reader(b);
        let kind = r.u16_be()?;
        let size = r.u16_be()? as usize;
        if kind != 1 || size + 20 != b.len() {
            return Err("not a STUN request");
        }
        r.take(16)?;
        let mut s = Self { all: b, signature: None, to: "", chosen: false };
        while r.left() >= 4 && s.signature.is_none() {
            let at = b.len() - r.left();
            let (kind, size) = (r.u16_be()?, r.u16_be()? as usize);
            let value = r.take(size)?;
            r.take((4 - size % 4) % 4)?;
            match kind {
                0x06 => s.to = std::str::from_utf8(value).map_err(|_| "the name in a STUN request isn't text")?.split(':').next().unwrap_or(""),
                0x25 => s.chosen = true,
                0x08 => s.signature = Some(at),
                _ => {}
            }
        }
        Ok(s)
    }
    /// Whether it comes from someone who knows the password.
    pub fn check(&self, password: &str) -> bool {
        let Some(at) = self.signature else { return false };
        let mut head = self.all[..at].to_vec();
        head[2..4].copy_from_slice(&((at + 24 - 20) as u16).to_be_bytes());
        self.all.get(at + 4..at + 24).is_some_and(|s| mac(password, &head).verify_slice(s).is_ok())
    }
    pub fn answer(&self, password: &str, from: SocketAddr) -> Vec<u8> {
        let mut w = Writer::new();
        w.u16_be(0x101).u16_be(0).bytes(&self.all[4..20]);
        let port = from.port() ^ (COOKIE >> 16) as u16;
        match from.ip().to_canonical() {
            IpAddr::V4(ip) => w.u16_be(0x20).u16_be(8).u16_be(1).u16_be(port).u32_be(ip.to_bits() ^ COOKIE),
            IpAddr::V6(ip) => {
                let mask = u128::from_be_bytes(self.all[4..20].try_into().unwrap_or_default());
                w.u16_be(0x20).u16_be(20).u16_be(2).u16_be(port).u128_be(ip.to_bits() ^ mask)
            }
        };
        sign(&mut w, password);
        w.0
    }
}
fn mac(password: &str, text: &[u8]) -> Hmac<sha1::Sha1> {
    let m = Hmac::new_from_slice(password.as_bytes()).expect("any length is fine");
    m.chain_update(text)
}
fn sign(w: &mut Writer, password: &str) {
    let n = w.0.len();
    w.0[2..4].copy_from_slice(&((n + 24 - 20) as u16).to_be_bytes());
    let s = mac(password, &w.0).finalize().into_bytes();
    w.u16_be(8).u16_be(20).bytes(&s);
    w.0[2..4].copy_from_slice(&((n + 32 - 20) as u16).to_be_bytes());
    let sum = crc32(&w.0) ^ 0x5354_554e;
    w.u16_be(0x8028).u16_be(4).u32_be(sum);
}
fn crc32(b: &[u8]) -> u32 {
    !b.iter().fold(!0u32, |c, b| (0..8).fold(c ^ *b as u32, |c, _| c >> 1 ^ (0xedb8_8320 & (c & 1).wrapping_neg())))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example of RFC 5769, section 2.1 and 2.2.
    #[test]
    fn official_examples() {
        let hex = |s: &str| -> Vec<u8> {
            let s: String = s.split_whitespace().collect();
            (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
        };
        let request = hex("000100582112a442b7e7a701bc34d686fa87dfae802200105354554e207465737420636c69656e74002400046e0001ff80290008932ff9b151263b36
            000600096576746a3a68367659202020000800149aeaa70cbfd8cb56781ef2b5b2d3f249c1b571a280280004e57a3bcf");
        assert!(is_stun(&request));
        let r = Request::read(&request).unwrap();
        assert_eq!((r.to, r.chosen), ("evtj", false));
        assert!(r.check("VOkJxbRl1RmTxUk/WvJxBt") && !r.check("VOkJxbRl1RmTxUk/WvJxBu"));
        let answer = r.answer("VOkJxbRl1RmTxUk/WvJxBt", "192.0.2.1:32853".parse().unwrap());
        assert_eq!(answer[20..32], hex("002000080001a147e112a643")[..]);
        let mut changed = request.clone();
        changed[30] ^= 1;
        assert!(!Request::read(&changed).unwrap().check("VOkJxbRl1RmTxUk/WvJxBt"));
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }
}
