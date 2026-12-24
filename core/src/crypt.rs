//! Locking files with passwords, and encrypting objects the way an open file does.

use crate::obj::*;
use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use hayro_syntax::xref::{CryptInfo, CryptKind};
use md5::{Digest, Md5};
use sha2::{Sha256, Sha384, Sha512};

pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("the system gives random numbers");
    b
}

pub fn md5(parts: &[&[u8]]) -> [u8; 16] {
    let mut h = Md5::new();
    parts.iter().for_each(|p| h.update(p));
    h.finalize().into()
}
pub fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    parts.iter().for_each(|p| h.update(p));
    h.finalize().into()
}

pub fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut s: [u8; 256] = std::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
        s.swap(i, j as usize);
    }
    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|b| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(s[i as usize]);
            s.swap(i as usize, j as usize);
            b ^ s[s[i as usize].wrapping_add(s[j as usize]) as usize]
        })
        .collect()
}

macro_rules! cbc {
    ($enc:ident, $dec:ident, $aes:ty) => {
        fn $enc(key: &[u8], iv: [u8; 16], data: &[u8]) -> Vec<u8> {
            let c = <$aes>::new_from_slice(key).expect("key length");
            let mut prev = iv;
            let mut out = Vec::with_capacity(data.len());
            for b in data.chunks_exact(16) {
                for (p, b) in prev.iter_mut().zip(b) {
                    *p ^= b;
                }
                let mut x = prev.into();
                c.encrypt_block(&mut x);
                prev = x.into();
                out.extend(prev);
            }
            out
        }
        #[allow(dead_code)]
        fn $dec(key: &[u8], iv: [u8; 16], data: &[u8]) -> Vec<u8> {
            let c = <$aes>::new_from_slice(key).expect("key length");
            let mut prev = iv;
            let mut out = Vec::with_capacity(data.len());
            for b in data.chunks_exact(16) {
                let a: [u8; 16] = b.try_into().unwrap();
                let mut x = a.into();
                c.decrypt_block(&mut x);
                let y: [u8; 16] = x.into();
                out.extend(y.iter().zip(prev).map(|(a, b)| a ^ b));
                prev = a;
            }
            out
        }
    };
}
cbc!(aes128_cbc, aes128_uncbc, aes::Aes128);
cbc!(aes256_cbc, aes256_uncbc, aes::Aes256);

/// AES with 256 bits, the end filled up as usual.
pub(crate) fn aes256_filled(key: &[u8], iv: [u8; 16], data: &[u8]) -> Vec<u8> {
    aes256_cbc(key, iv, &pad(data))
}

fn pad(data: &[u8]) -> Vec<u8> {
    let n = 16 - data.len() % 16;
    let mut v = data.to_vec();
    v.extend(std::iter::repeat_n(n as u8, n));
    v
}

/// Encrypts the strings and streams of objects as they are written.
#[derive(Clone, Debug)]
pub struct Locker(pub CryptInfo);

impl Locker {
    fn run(&self, id: Id, kind: CryptKind, data: &[u8]) -> Vec<u8> {
        let obj_key = |aes: bool| {
            let n = id.num.to_le_bytes();
            let g = id.gen_.to_le_bytes();
            let salt: &[u8] = if aes { b"sAlT" } else { b"" };
            md5(&[&self.0.key, &n[..3], &g, salt])[..(self.0.key.len() + 5).min(16)].to_vec()
        };
        match kind {
            CryptKind::None => data.to_vec(),
            CryptKind::Rc4 => rc4(&obj_key(false), data),
            CryptKind::Aes128 => {
                let iv = random::<16>();
                let mut v = iv.to_vec();
                v.extend(aes128_cbc(&obj_key(true), iv, &pad(data)));
                v
            }
            CryptKind::Aes256 => {
                let iv = random::<16>();
                let mut v = iv.to_vec();
                v.extend(aes256_cbc(&self.0.key, iv, &pad(data)));
                v
            }
        }
    }
    pub fn string(&self, id: Id, s: &[u8]) -> Vec<u8> {
        self.run(id, self.0.strings, s)
    }
    pub fn stream(&self, id: Id, s: &[u8]) -> Vec<u8> {
        self.run(id, self.0.streams, s)
    }
}

/// What people may do without the owner password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Allowed {
    pub print: bool,
    pub change: bool,
    pub copy: bool,
    pub comment: bool,
    pub fill: bool,
    pub assemble: bool,
}

impl Default for Allowed {
    fn default() -> Self {
        Self { print: true, change: true, copy: true, comment: true, fill: true, assemble: true }
    }
}

impl Allowed {
    pub fn bits(self) -> i32 {
        let mut p: u32 = 0xffff_f0c0 | 1 << 9;
        for (on, bit) in [
            (self.print, 1 << 2 | 1 << 11),
            (self.change, 1 << 3),
            (self.copy, 1 << 4),
            (self.comment, 1 << 5),
            (self.fill || self.comment, 1 << 8),
            (self.assemble || self.change, 1 << 10),
        ] {
            if on {
                p |= bit;
            } else {
                p &= !bit;
            }
        }
        p as i32
    }
    pub fn from_bits(p: i64) -> Self {
        let b = |n: u32| p >> n & 1 == 1;
        Self {
            print: b(2),
            change: b(3),
            copy: b(4),
            comment: b(5),
            fill: b(8) || b(5),
            assemble: b(10) || b(3),
        }
    }
}

/// How to lock a file.
#[derive(Clone, Debug)]
pub struct NewLock {
    /// Needed to open the file. Empty: anyone can open it.
    pub open: String,
    /// Needed to change the security. Empty: the same as `open`.
    pub owner: String,
    pub allowed: Allowed,
    /// 256-bit AES (Acrobat X and later), otherwise 128-bit AES (Acrobat 7 and later).
    pub strong: bool,
}
impl Default for NewLock {
    fn default() -> Self {
        Self { open: String::new(), owner: String::new(), allowed: Allowed::default(), strong: true }
    }
}

const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08,
    0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

fn pad_password(p: &[u8]) -> [u8; 32] {
    let mut o = [0; 32];
    let n = p.len().min(32);
    o[..n].copy_from_slice(&p[..n]);
    o[n..].copy_from_slice(&PAD[..32 - n]);
    o
}

fn hash_r6(pass: &[u8], salt: &[u8], user: &[u8]) -> [u8; 32] {
    let mut k = sha256(&[pass, salt, user]).to_vec();
    let mut round = 0u32;
    loop {
        let one = [pass, &k, user].concat();
        let k1 = one.repeat(64);
        let e = aes128_cbc(&k[..16], k[16..32].try_into().unwrap(), &k1);
        k = match e[..16].iter().map(|&b| b as u32).sum::<u32>() % 3 {
            0 => Sha256::digest(&e).to_vec(),
            1 => Sha384::digest(&e).to_vec(),
            _ => Sha512::digest(&e).to_vec(),
        };
        round += 1;
        if round >= 64 && *e.last().unwrap() as u32 <= round - 32 {
            break;
        }
    }
    k[..32].try_into().unwrap()
}

impl NewLock {
    /// The encryption dictionary, and what encrypts the objects.
    pub fn make(&self, file_id: &[u8]) -> (Dict, Locker) {
        let p = self.allowed.bits();
        let owner = if self.owner.is_empty() { &self.open } else { &self.owner };
        let filter = |cfm: &str, len: i32| {
            dict! {"StdCF" => dict!{"CFM" => name(cfm), "AuthEvent" => name("DocOpen"), "Length" => len}}
        };
        if self.strong {
            let key = random::<32>();
            let cut = |s: &str| s.as_bytes()[..s.len().min(127)].to_vec();
            let (up, op) = (cut(&self.open), cut(owner));
            let (us, uk) = (random::<8>(), random::<8>());
            let mut u = hash_r6(&up, &us, &[]).to_vec();
            u.extend(us);
            u.extend(uk);
            let ue = aes256_cbc(&hash_r6(&up, &uk, &[]), [0; 16], &key);
            let (os, ok) = (random::<8>(), random::<8>());
            let mut o = hash_r6(&op, &os, &u).to_vec();
            o.extend(os);
            o.extend(ok);
            let oe = aes256_cbc(&hash_r6(&op, &ok, &u), [0; 16], &key);
            let mut perms = [0u8; 16];
            perms[..4].copy_from_slice(&p.to_le_bytes());
            perms[4..8].copy_from_slice(&[0xff; 4]);
            perms[8..12].copy_from_slice(b"Tadb");
            perms[12..].copy_from_slice(&random::<4>());
            let perms = aes256_cbc(&key, [0; 16], &perms);
            let d = dict! {
                "Filter" => name("Standard"), "V" => 5, "R" => 6, "Length" => 256, "P" => p,
                "U" => u, "O" => o, "UE" => ue, "OE" => oe, "Perms" => perms,
                "CF" => filter("AESV3", 32), "StmF" => name("StdCF"), "StrF" => name("StdCF"),
                "EncryptMetadata" => true,
            };
            let info = CryptInfo {
                key: key.to_vec(),
                strings: CryptKind::Aes256,
                streams: CryptKind::Aes256,
                plain_metadata: false,
                owner: true,
            };
            (d, Locker(info))
        } else {
            let bytes = |s: &str| encode_text(s);
            let mut h = md5(&[&pad_password(&bytes(owner))]);
            for _ in 0..50 {
                h = md5(&[&h]);
            }
            let mut o = pad_password(&bytes(&self.open)).to_vec();
            for i in 0..20u8 {
                let k: Vec<u8> = h.iter().map(|b| b ^ i).collect();
                o = rc4(&k, &o);
            }
            let mut key = md5(&[&pad_password(&bytes(&self.open)), &o, &p.to_le_bytes(), file_id]);
            for _ in 0..50 {
                key = md5(&[&key]);
            }
            let mut u = md5(&[&PAD, file_id]).to_vec();
            for i in 0..20u8 {
                let k: Vec<u8> = key.iter().map(|b| b ^ i).collect();
                u = rc4(&k, &u);
            }
            u.extend([0; 16]);
            let d = dict! {
                "Filter" => name("Standard"), "V" => 4, "R" => 4, "Length" => 128, "P" => p,
                "U" => u, "O" => o,
                "CF" => filter("AESV2", 16), "StmF" => name("StdCF"), "StrF" => name("StdCF"),
                "EncryptMetadata" => true,
            };
            let info = CryptInfo {
                key: key.to_vec(),
                strings: CryptKind::Aes128,
                streams: CryptKind::Aes128,
                plain_metadata: false,
                owner: true,
            };
            (d, Locker(info))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ciphers() {
        assert_eq!(rc4(b"Key", b"Plaintext"), [0xBB, 0xF3, 0x16, 0xE8, 0xD9, 0x40, 0xAF, 0x0A, 0xD3]);
        let k = [7u8; 32];
        let d = pad(b"some words to hide away safely");
        assert_eq!(aes256_uncbc(&k, [3; 16], &aes256_cbc(&k, [3; 16], &d)), d);
        assert_eq!(aes128_uncbc(&k[..16], [3; 16], &aes128_cbc(&k[..16], [3; 16], &d)), d);
        assert_eq!(Allowed::from_bits(Allowed::default().bits() as i64), Allowed::default());
    }
}
