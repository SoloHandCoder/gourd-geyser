//! What is inside of RakNet and NetherNet messages: many packets together, compressed, and over RakNet encrypted.
use crate::auth::{Key, Refused, Secret, base64};
use crate::host::{Ms, ctr, random};
use crate::io::{Bad, Reader, Writer};
use serde_json::json;
use sha2::{Digest, Sha256};

/// No version has this many packets in one message.
const MAX_PACKETS: usize = 1600;
/// Batches smaller than this are sent as they are.
const COMPRESS_FROM: usize = 512;
/// What a connection may unpack: this much at once, and [`REFILL`] bytes more every millisecond. A login has up to 10 MB.
const MAX_UNPACKED: usize = 16 << 20;
const REFILL: u64 = 2048;

pub struct Wire {
    compress: bool,
    cipher: Option<Cipher>,
    agreed: Option<Cipher>,
    /// Bytes it may still unpack.
    budget: usize,
    last: Ms,
}
struct Cipher {
    key: [u8; 32],
    counter: [u8; 16],
    /// Bytes and messages so far, in and out.
    received: (u64, u64),
    sent: (u64, u64),
}
impl Cipher {
    fn new(key: [u8; 32]) -> Self {
        let mut counter = [0; 16];
        counter[..12].copy_from_slice(&key[..12]);
        counter[15] = 2;
        Self { key, counter, received: (0, 0), sent: (0, 0) }
    }
    fn checksum(&self, number: u64, plain: &[u8]) -> [u8; 8] {
        let h = Sha256::new().chain_update(number.to_le_bytes()).chain_update(plain).chain_update(self.key).finalize();
        h[..8].try_into().unwrap_or_default()
    }
    fn open(&mut self, data: &[u8]) -> Result<Vec<u8>, Bad> {
        let mut plain = ctr(&self.key, self.counter, self.received.0, data).ok_or("the decryption failed")?;
        let end = plain.len().checked_sub(8).ok_or("an encrypted message is too short")?;
        if plain[end..] != self.checksum(self.received.1, &plain[..end]) {
            return Err("the checksum of an encrypted message is wrong");
        }
        self.received = (self.received.0 + data.len() as u64, self.received.1 + 1);
        plain.truncate(end);
        Ok(plain)
    }
    fn seal(&mut self, mut data: Vec<u8>) -> Vec<u8> {
        let sum = self.checksum(self.sent.1, &data);
        data.extend_from_slice(&sum);
        let sealed = ctr(&self.key, self.counter, self.sent.0, &data).unwrap_or_default();
        self.sent = (self.sent.0 + data.len() as u64, self.sent.1 + 1);
        sealed
    }
}

/// A packet: its number and content.
pub type Packet = (u16, Vec<u8>);

impl Default for Wire {
    fn default() -> Self {
        Self { compress: false, cipher: None, agreed: None, budget: MAX_UNPACKED, last: 0 }
    }
}
impl Wire {
    /// From now on, both sides say how each message is compressed.
    pub fn compress(&mut self) {
        self.compress = true;
    }
    /// Agrees on a key with the client. Gives the text for the packet that tells the client, which has to be sent before
    /// [`start_encryption`](Self::start_encryption).
    pub fn agree(&mut self, client: &Key) -> Result<String, Refused> {
        let (own, salt) = (Secret::new(), random::<16>());
        let key = Sha256::new().chain_update(salt).chain_update(own.shared(client)?).finalize();
        self.agreed = Some(Cipher::new(key.into()));
        let header = json!({ "alg": "ES384", "x5u": own.public().text() });
        Ok(own.sign(&header, &json!({ "salt": base64(&salt) }).to_string()))
    }
    pub fn start_encryption(&mut self) {
        self.cipher = self.agreed.take();
    }
    pub fn read(&mut self, now: Ms, data: &[u8]) -> Result<Vec<Packet>, Bad> {
        self.budget = (self.budget as u64 + now.saturating_sub(self.last) * REFILL).min(MAX_UNPACKED as u64) as usize;
        self.last = now;
        let plain;
        let mut data = data;
        if let Some(c) = &mut self.cipher {
            plain = c.open(data)?;
            data = &plain;
        }
        let unpacked;
        if self.compress {
            let (kind, rest) = data.split_first().ok_or("a message is empty")?;
            data = match kind {
                255 => rest,
                0 => {
                    let limit = self.budget;
                    unpacked = miniz_oxide::inflate::decompress_to_vec_with_limit(rest, limit).map_err(|e| match e.status {
                        miniz_oxide::inflate::TINFLStatus::HasMoreOutput => "it sent too much compressed data",
                        _ => "a message isn't compressed right",
                    })?;
                    &unpacked
                }
                _ => return Err("a message is compressed in another way than agreed"),
            };
        }
        self.budget = self.budget.checked_sub(data.len()).ok_or("it sent too much")?;
        let mut r = Reader(data);
        let mut out = vec![];
        while r.left() > 0 {
            if out.len() == MAX_PACKETS {
                return Err("too many packets in one message");
            }
            let mut p = Reader(r.blob()?);
            let head = p.uvar()?;
            // the bits above would be for split screen guests
            out.push(((head & 0x3ff) as u16, p.0.to_vec()));
        }
        Ok(out)
    }
    pub fn write(&mut self, packets: &[Packet]) -> Vec<u8> {
        let mut w = Writer::new();
        for (id, content) in packets {
            let mut head = Writer::new();
            head.uvar(*id as u32);
            w.uvar((head.0.len() + content.len()) as u32).bytes(&head.0).bytes(content);
        }
        let mut data = w.0;
        if self.compress {
            data = if data.len() >= COMPRESS_FROM {
                let mut packed = vec![0];
                packed.extend(miniz_oxide::deflate::compress_to_vec(&data, 3));
                packed
            } else {
                [&[255], &data[..]].concat()
            };
        }
        match &mut self.cipher {
            Some(c) => c.seal(data),
            None => data,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floods_of_zeros_are_refused() {
        let mut w = Wire::default();
        w.compress();
        let mut zeros = vec![0];
        zeros.extend(miniz_oxide::deflate::compress_to_vec(&vec![0; 40 << 20], 9));
        assert_eq!(w.read(0, &zeros), Err("it sent too much compressed data"));
        // many smaller ones are no way around it
        let mut w = Wire::default();
        w.compress();
        let mut some = vec![0];
        let mut packet = Writer::new();
        packet.uvar(3 << 20).bytes(&vec![0; 3 << 20]);
        some.extend(miniz_oxide::deflate::compress_to_vec(&packet.0, 9));
        assert_eq!((0..10).filter(|_| w.read(0, &some).is_ok()).count(), 5);
        assert!(w.read(10_000, &some).is_ok());
    }
    #[test]
    fn nonsense() {
        let mut w = Wire::default();
        assert!(w.read(0, &[5, 1]).is_err() && w.read(0, &[0]).is_err() && w.read(0, &[]).is_ok());
        assert_eq!(w.read(0, &[3, 0xc1, 2, 9]), Ok(vec![(0x141, vec![9])]));
        w.compress();
        assert!(w.read(0, &[]).is_err() && w.read(0, &[1, 2, 3]).is_err() && w.read(0, &[0, 2, 3]).is_err());
        w.agree(&Secret::new().public()).unwrap();
        w.start_encryption();
        assert!(w.read(0, &[]).is_err() && w.read(0, &[9; 20]).is_err());
    }
}
