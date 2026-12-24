//! What needs the processor or the system: randomness and AES. In the server the plugin host does it; in tests other crates.

#[cfg(target_arch = "wasm32")]
mod imp {
    pub fn random<const N: usize>() -> [u8; N] {
        gourd_plugin::random_bytes()
    }
    pub fn gcm_seal(key: &[u8], nonce: [u8; 12], extra: &[u8], data: &[u8]) -> Option<Vec<u8>> {
        gourd_plugin::aes_gcm_encrypt(key, nonce, extra, data).ok()
    }
    pub fn gcm_open(key: &[u8], nonce: [u8; 12], extra: &[u8], data: &[u8]) -> Option<Vec<u8>> {
        gourd_plugin::aes_gcm_decrypt(key, nonce, extra, data).ok()
    }
    pub fn ctr(key: &[u8; 32], counter: [u8; 16], offset: u64, data: &[u8]) -> Option<Vec<u8>> {
        gourd_plugin::aes_ctr(key, counter, offset, data).ok()
    }
}
#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use aes_gcm::aead::{Aead, KeyInit, Payload};
    use ctr::cipher::{KeyIvInit, StreamCipher, StreamCipherSeek};

    pub fn random<const N: usize>() -> [u8; N] {
        let mut b = [0; N];
        getrandom::fill(&mut b).expect("randomness");
        b
    }
    pub fn gcm_seal(key: &[u8], nonce: [u8; 12], aad: &[u8], msg: &[u8]) -> Option<Vec<u8>> {
        aes_gcm::Aes128Gcm::new_from_slice(key).ok()?.encrypt(&nonce.into(), Payload { msg, aad }).ok()
    }
    pub fn gcm_open(key: &[u8], nonce: [u8; 12], aad: &[u8], msg: &[u8]) -> Option<Vec<u8>> {
        aes_gcm::Aes128Gcm::new_from_slice(key).ok()?.decrypt(&nonce.into(), Payload { msg, aad }).ok()
    }
    pub fn ctr(key: &[u8; 32], counter: [u8; 16], offset: u64, data: &[u8]) -> Option<Vec<u8>> {
        let mut c = ctr::Ctr128BE::<aes::Aes256>::new(key.into(), &counter.into());
        c.try_seek(offset).ok()?;
        let mut out = data.to_vec();
        c.try_apply_keystream(&mut out).ok()?;
        Some(out)
    }
}
pub use imp::*;

/// The time since some moment in the past, in milliseconds.
pub type Ms = u64;
