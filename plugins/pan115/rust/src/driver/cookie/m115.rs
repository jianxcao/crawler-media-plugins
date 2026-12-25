//! Pure Rust 1:1 port of `115driver/pkg/crypto/m115` (RSA-1024 + XOR envelope).

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use num_bigint::BigUint;
use rand::RngCore;

use crate::driver::DriverError;

const MODULUS_HEX: &str = concat!(
    "8686980c0f5a24c4b9d43020cd2c22703ff3f450756529058b1cf88f09b86021",
    "36477198a6e2683149659bd122c33592fdb5ad47944ad1ea4d36c6b172aad633",
    "8c3bb6ac6227502d010993ac967d1aef00f0c8e038de2e4d3bc2ec368af2e9f1",
    "0a6f1eda4f7262f136420c07c331b871bf139f74f3010e3c4fe57df3afb71683"
);
const EXPONENT: u32 = 0x10001;
const KEY_LEN: usize = 128;

const XOR_KEY_SEED: [u8; 144] = [
    0xf0, 0xe5, 0x69, 0xae, 0xbf, 0xdc, 0xbf, 0x8a, 0x1a, 0x45, 0xe8, 0xbe, 0x7d, 0xa6, 0x73, 0xb8,
    0xde, 0x8f, 0xe7, 0xc4, 0x45, 0xda, 0x86, 0xc4, 0x9b, 0x64, 0x8b, 0x14, 0x6a, 0xb4, 0xf1, 0xaa,
    0x38, 0x01, 0x35, 0x9e, 0x26, 0x69, 0x2c, 0x86, 0x00, 0x6b, 0x4f, 0xa5, 0x36, 0x34, 0x62, 0xa6,
    0x2a, 0x96, 0x68, 0x18, 0xf2, 0x4a, 0xfd, 0xbd, 0x6b, 0x97, 0x8f, 0x4d, 0x8f, 0x89, 0x13, 0xb7,
    0x6c, 0x8e, 0x93, 0xed, 0x0e, 0x0d, 0x48, 0x3e, 0xd7, 0x2f, 0x88, 0xd8, 0xfe, 0xfe, 0x7e, 0x86,
    0x50, 0x95, 0x4f, 0xd1, 0xeb, 0x83, 0x26, 0x34, 0xdb, 0x66, 0x7b, 0x9c, 0x7e, 0x9d, 0x7a, 0x81,
    0x32, 0xea, 0xb6, 0x33, 0xde, 0x3a, 0xa9, 0x59, 0x34, 0x66, 0x3b, 0xaa, 0xba, 0x81, 0x60, 0x48,
    0xb9, 0xd5, 0x81, 0x9c, 0xf8, 0x6c, 0x84, 0x77, 0xff, 0x54, 0x78, 0x26, 0x5f, 0xbe, 0xe8, 0x1e,
    0x36, 0x9f, 0x34, 0x80, 0x5c, 0x45, 0x2c, 0x9b, 0x76, 0xd5, 0x1b, 0x8f, 0xcc, 0xc3, 0xb8, 0xf5,
];

const XOR_CLIENT_KEY: [u8; 12] = [
    0x78, 0x06, 0xad, 0x4c, 0x33, 0x86, 0x5d, 0x18, 0x4c, 0x01, 0x3f, 0x46,
];

pub type M115Key = [u8; 16];

pub fn generate_key() -> M115Key {
    let mut key = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut key);
    key
}

fn xor_derive_key(seed: &[u8], size: usize) -> Vec<u8> {
    let mut key = vec![0u8; size];
    for i in 0..size {
        key[i] = seed[i].wrapping_add(XOR_KEY_SEED[size * i]) ^ XOR_KEY_SEED[size * (size - i - 1)];
    }
    key
}

fn xor_transform(data: &mut [u8], key: &[u8]) {
    let mod_len = data.len() % 4;
    for i in 0..mod_len {
        data[i] ^= key[i % key.len()];
    }
    for i in mod_len..data.len() {
        data[i] ^= key[(i - mod_len) % key.len()];
    }
}

fn rsa_mod_n() -> BigUint {
    BigUint::parse_bytes(MODULUS_HEX.as_bytes(), 16).expect("valid static RSA modulus")
}

fn rsa_encrypt(input: &[u8]) -> Vec<u8> {
    let n = rsa_mod_n();
    let e = BigUint::from(EXPONENT);
    let mut out = Vec::new();
    let mut rng = rand::thread_rng();
    for chunk in input.chunks(KEY_LEN - 11) {
        let pad_size = KEY_LEN - chunk.len() - 3;
        let mut block = vec![0u8; KEY_LEN];
        block[0] = 0x00;
        block[1] = 0x02;
        let mut raw_pad = vec![0u8; pad_size];
        rng.fill_bytes(&mut raw_pad);
        for (i, b) in raw_pad.into_iter().enumerate() {
            block[2 + i] = (b % 0xff) + 0x01;
        }
        block[pad_size + 2] = 0x00;
        block[pad_size + 3..].copy_from_slice(chunk);
        let encrypted = BigUint::from_bytes_be(&block).modpow(&e, &n).to_bytes_be();
        if encrypted.len() < KEY_LEN {
            out.extend(std::iter::repeat_n(0u8, KEY_LEN - encrypted.len()));
        }
        out.extend_from_slice(&encrypted);
    }
    out
}

fn rsa_decrypt(input: &[u8]) -> Vec<u8> {
    let n = rsa_mod_n();
    let e = BigUint::from(EXPONENT);
    let mut out = Vec::new();
    for chunk in input.chunks(KEY_LEN) {
        let dec = BigUint::from_bytes_be(chunk).modpow(&e, &n).to_bytes_be();
        if let Some(pos) = dec.iter().enumerate().skip(1).find(|(_, b)| **b == 0).map(|(i, _)| i) {
            out.extend_from_slice(&dec[pos + 1..]);
        }
    }
    out
}

pub fn encode(input: &[u8], key: &M115Key) -> String {
    let mut buf = vec![0u8; 16 + input.len()];
    buf[..16].copy_from_slice(key);
    buf[16..].copy_from_slice(input);
    xor_transform(&mut buf[16..], &xor_derive_key(key, 4));
    buf[16..].reverse();
    xor_transform(&mut buf[16..], &XOR_CLIENT_KEY);
    BASE64.encode(rsa_encrypt(&buf))
}

pub fn decode(input: &str, key: &M115Key) -> Result<Vec<u8>, DriverError> {
    let raw = BASE64
        .decode(input.trim())
        .map_err(|e| DriverError::Crypto(format!("m115 base64 decode failed: {e}")))?;
    let dec = rsa_decrypt(&raw);
    if dec.len() < 16 {
        return Err(DriverError::Crypto("m115 decrypted payload too short".into()));
    }
    let mut out = dec[16..].to_vec();
    xor_transform(&mut out, &xor_derive_key(&dec[..16], 12));
    out.reverse();
    xor_transform(&mut out, &xor_derive_key(key, 4));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m115_encode_produces_valid_rsa_blocks_and_xor_inverse() {
        let key = generate_key();
        let plain = br#"{"pickcode":"abc123456"}"#;
        let encoded = encode(plain, &key);
        let raw = BASE64.decode(&encoded).unwrap();
        assert_eq!(raw.len() % KEY_LEN, 0);

        // Verify XOR transform is self-inverse for both derived keys.
        let mut data = plain.to_vec();
        let dk4 = xor_derive_key(&key, 4);
        let dk12 = xor_derive_key(&key, 12);
        xor_transform(&mut data, &dk4);
        data.reverse();
        xor_transform(&mut data, &dk12);
        xor_transform(&mut data, &dk12);
        data.reverse();
        xor_transform(&mut data, &dk4);
        assert_eq!(data, plain);
    }
}
