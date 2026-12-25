//! Pure Rust 1:1 port of `115driver/pkg/crypto/ec115` (P-224 ECDH + AES-128-CBC + LZ4).

use aes::Aes128;
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use cbc::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
use crc32fast::Hasher as Crc32;
use p224::ecdh::EphemeralSecret;
use p224::elliptic_curve::sec1::ToEncodedPoint;
use p224::{EncodedPoint, PublicKey};
use rand::Rng;

use crate::driver::DriverError;

type Aes128CbcEnc = cbc::Encryptor<Aes128>;
type Aes128CbcDec = cbc::Decryptor<Aes128>;

const REMOTE_PUB_KEY: [u8; 56] = [
    0x57, 0xA2, 0x92, 0x57, 0xCD, 0x23, 0x20, 0xE5, 0xD6, 0xD1, 0x43, 0x32, 0x2F, 0xA4, 0xBB, 0x8A,
    0x3C, 0xF9, 0xD3, 0xCC, 0x62, 0x3E, 0xF5, 0xED, 0xAC, 0x62, 0xB7, 0x67, 0x8A, 0x89, 0xC9, 0x1A,
    0x83, 0xBA, 0x80, 0x0D, 0x61, 0x29, 0xF5, 0x22, 0xD0, 0x34, 0xC8, 0x95, 0xDD, 0x24, 0x65, 0x24,
    0x3A, 0xDD, 0xC2, 0x50, 0x95, 0x3B, 0xEE, 0xBA,
];

const CRC_SALT: &[u8] = b"^j>WD3Kr?J2gLFjD4W2y@";
const P224_BASE_LEN: usize = 28;

pub struct Ec115Cipher {
    key: [u8; 16],
    iv: [u8; 16],
    pub_key: Vec<u8>,
}

impl Ec115Cipher {
    pub fn new() -> Result<Self, DriverError> {
        let mut uncompressed = [0u8; 57];
        uncompressed[0] = 0x04;
        uncompressed[1..].copy_from_slice(&REMOTE_PUB_KEY);
        let remote_point = EncodedPoint::from_bytes(uncompressed)
            .map_err(|e| DriverError::Crypto(format!("invalid remote P-224 point: {e}")))?;
        let remote_pub = PublicKey::from_sec1_bytes(remote_point.as_bytes())
            .map_err(|e| DriverError::Crypto(format!("invalid remote P-224 key: {e}")))?;

        let secret = EphemeralSecret::random(&mut rand::thread_rng());
        let my_pub = secret.public_key();
        let compressed = my_pub.to_encoded_point(true);
        let cbytes = compressed.as_bytes();
        if cbytes.len() != P224_BASE_LEN + 1 {
            return Err(DriverError::Crypto("unexpected P-224 compressed key length".into()));
        }
        let mut pub_key = Vec::with_capacity(cbytes.len() + 1);
        pub_key.push((P224_BASE_LEN + 1) as u8);
        pub_key.extend_from_slice(cbytes);

        let shared = secret.diffie_hellman(&remote_pub);
        let sbytes = shared.raw_secret_bytes();
        if sbytes.len() < 16 {
            return Err(DriverError::Crypto("short ECDH shared secret".into()));
        }
        let mut key = [0u8; 16];
        let mut iv = [0u8; 16];
        key.copy_from_slice(&sbytes[..16]);
        iv.copy_from_slice(&sbytes[sbytes.len() - 16..]);
        Ok(Self { key, iv, pub_key })
    }

    pub fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>, DriverError> {
        let mut buf = vec![0u8; plaintext.len() + 16];
        buf[..plaintext.len()].copy_from_slice(plaintext);
        let enc = Aes128CbcEnc::new(&self.key.into(), &self.iv.into())
            .encrypt_padded_mut::<Pkcs7>(&mut buf, plaintext.len())
            .map_err(|e| DriverError::Crypto(format!("ec115 encrypt failed: {e}")))?;
        Ok(enc.to_vec())
    }

    pub fn decrypt(&self, ciphertext: &[u8]) -> Result<Vec<u8>, DriverError> {
        let aligned_len = ciphertext.len() - (ciphertext.len() % 16);
        if aligned_len == 0 {
            return Err(DriverError::Crypto("ec115 ciphertext too short".into()));
        }
        let mut buf = ciphertext[..aligned_len].to_vec();
        let dec = Aes128CbcDec::new(&self.key.into(), &self.iv.into())
            .decrypt_padded_mut::<cbc::cipher::block_padding::NoPadding>(&mut buf)
            .map_err(|e| DriverError::Crypto(format!("ec115 decrypt failed: {e}")))?;
        if dec.len() < 2 {
            return Err(DriverError::Crypto("ec115 decrypted block too short".into()));
        }
        let lz4_len = (dec[0] as usize) | ((dec[1] as usize) << 8);
        if 2 + lz4_len > dec.len() {
            return Err(DriverError::Crypto("ec115 lz4 length out of bounds".into()));
        }
        lz4_flex::block::decompress(&dec[2..2 + lz4_len], 0x2000)
            .map_err(|e| DriverError::Crypto(format!("ec115 lz4 decompress failed: {e}")))
    }

    pub fn encode_token(&self, timestamp: i64) -> String {
        let mut rng = rand::thread_rng();
        let r1: u8 = rng.r#gen();
        let r2: u8 = rng.r#gen();
        self.encode_token_with_random(timestamp, r1, r2)
    }

    pub fn encode_token_with_random(&self, timestamp: i64, r1: u8, r2: u8) -> String {
        let mut tmp = Vec::with_capacity(48);
        let time_bytes = (timestamp as u32).to_be_bytes();
        for &b in &self.pub_key[..15] {
            tmp.push(b ^ r1);
        }
        tmp.push(r1);
        tmp.push(0x73 ^ r1);
        tmp.extend_from_slice(&[r1, r1, r1]);
        for i in 0..4 {
            tmp.push(r1 ^ time_bytes[3 - i]);
        }
        for &b in &self.pub_key[15..] {
            tmp.push(b ^ r2);
        }
        tmp.push(r2);
        tmp.push(0x01 ^ r2);
        tmp.extend_from_slice(&[r2, r2, r2]);

        let mut hasher = Crc32::new();
        hasher.update(CRC_SALT);
        hasher.update(&tmp);
        let crc = hasher.finalize().to_be_bytes();
        for i in 0..4 {
            tmp.push(crc[3 - i]);
        }
        BASE64.encode(tmp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ec115_encrypt_and_token_match_protocol_structure() {
        let c = Ec115Cipher::new().unwrap();
        let plain = b"appid=0&appversion=35.6.0.3&userid=12345";
        let ct = c.encrypt(plain).unwrap();
        assert_eq!(ct.len() % 16, 0);

        // Encrypt an LZ4-framed payload and verify decrypt roundtrip.
        let compressed = lz4_flex::block::compress(br#"{"status":2,"state":true}"#);
        let mut frame = Vec::with_capacity(2 + compressed.len());
        frame.push((compressed.len() & 0xff) as u8);
        frame.push(((compressed.len() >> 8) & 0xff) as u8);
        frame.extend_from_slice(&compressed);
        let enc_frame = c.encrypt(&frame).unwrap();
        let dec = c.decrypt(&enc_frame).unwrap();
        assert_eq!(dec, br#"{"status":2,"state":true}"#);

        // Verify token decodes to 48 bytes with matching reversed CRC32.
        let tok = c.encode_token_with_random(1_700_000_000, 0x2a, 0x55);
        let raw = BASE64.decode(tok).unwrap();
        assert_eq!(raw.len(), 48);
        let mut h = Crc32::new();
        h.update(CRC_SALT);
        h.update(&raw[..44]);
        let crc = h.finalize().to_be_bytes();
        assert_eq!(&raw[44..48], &[crc[3], crc[2], crc[1], crc[0]]);
    }
}
