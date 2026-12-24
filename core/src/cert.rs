//! Certificates and keys: reading them, making them, and checking signatures with them.

use crate::der::{self, BITS, Der, OCTETS, SEQ, around, method, oid, seq, settled, tlv, uint};
use aes::cipher::{Block, BlockCipherDecrypt, BlockSizeUser, KeyInit};
use hmac::{Hmac, Mac};
use sha2::Digest;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hash {
    Md5,
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    pub fn of(id: &str) -> Option<Self> {
        Some(match id {
            "1.2.840.113549.2.5" => Self::Md5,
            "1.3.14.3.2.26" => Self::Sha1,
            "2.16.840.1.101.3.4.2.1" => Self::Sha256,
            "2.16.840.1.101.3.4.2.2" => Self::Sha384,
            "2.16.840.1.101.3.4.2.3" => Self::Sha512,
            _ => return None,
        })
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Md5 => "1.2.840.113549.2.5",
            Self::Sha1 => "1.3.14.3.2.26",
            Self::Sha256 => "2.16.840.1.101.3.4.2.1",
            Self::Sha384 => "2.16.840.1.101.3.4.2.2",
            Self::Sha512 => "2.16.840.1.101.3.4.2.3",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Md5 => "MD5",
            Self::Sha1 => "SHA-1",
            Self::Sha256 => "SHA-256",
            Self::Sha384 => "SHA-384",
            Self::Sha512 => "SHA-512",
        }
    }
    /// Those that can be tricked with today's computers.
    pub fn weak(self) -> bool {
        matches!(self, Self::Md5 | Self::Sha1)
    }
    pub fn len(self) -> usize {
        match self {
            Self::Md5 => 16,
            Self::Sha1 => 20,
            Self::Sha256 => 32,
            Self::Sha384 => 48,
            Self::Sha512 => 64,
        }
    }
    pub fn run(self, parts: &[&[u8]]) -> Vec<u8> {
        fn go<D: Digest>(parts: &[&[u8]]) -> Vec<u8> {
            let mut h = D::new();
            parts.iter().for_each(|p| h.update(p));
            h.finalize().to_vec()
        }
        match self {
            Self::Md5 => go::<md5::Md5>(parts),
            Self::Sha1 => go::<sha1::Sha1>(parts),
            Self::Sha256 => go::<sha2::Sha256>(parts),
            Self::Sha384 => go::<sha2::Sha384>(parts),
            Self::Sha512 => go::<sha2::Sha512>(parts),
        }
    }
    fn hmac(self, key: &[u8], parts: &[&[u8]]) -> Vec<u8> {
        macro_rules! go {
            ($t:ty) => {{
                let mut h = <Hmac<$t> as KeyInit>::new_from_slice(key).expect("any length will do");
                parts.iter().for_each(|p| h.update(p));
                h.finalize().into_bytes().to_vec()
            }};
        }
        match self {
            Self::Md5 => go!(md5::Md5),
            Self::Sha1 => go!(sha1::Sha1),
            Self::Sha256 => go!(sha2::Sha256),
            Self::Sha384 => go!(sha2::Sha384),
            Self::Sha512 => go!(sha2::Sha512),
        }
    }
}

/// How a signature was made.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scheme {
    Rsa(Hash),
    /// With the length of the salt.
    Pss(Hash, usize),
    Ec(Hash),
}

impl Scheme {
    /// From the name of the method; `hash` is used when the name does not say which one.
    pub fn read(alg: &Der, hash: Option<Hash>) -> Option<Self> {
        let k = alg.kids();
        Some(match k.first()?.oid().as_str() {
            "1.2.840.113549.1.1.1" => Self::Rsa(hash?),
            "1.2.840.113549.1.1.4" => Self::Rsa(Hash::Md5),
            "1.2.840.113549.1.1.5" | "1.3.14.3.2.29" => Self::Rsa(Hash::Sha1),
            "1.2.840.113549.1.1.11" => Self::Rsa(Hash::Sha256),
            "1.2.840.113549.1.1.12" => Self::Rsa(Hash::Sha384),
            "1.2.840.113549.1.1.13" => Self::Rsa(Hash::Sha512),
            "1.2.840.113549.1.1.10" => {
                let p = k.get(1).copied();
                let h = p.and_then(|p| p.part(0)).and_then(|h| h.kid(0)?.kid(0)).map_or(Some(Hash::Sha1), |h| Hash::of(&h.oid()))?;
                let salt = p.and_then(|p| p.part(2)).and_then(|s| s.kid(0)?.small()).unwrap_or(20);
                Self::Pss(h, usize::try_from(salt).ok().filter(|s| *s <= 512)?)
            }
            "1.2.840.10045.2.1" => Self::Ec(hash?),
            "1.2.840.10045.4.1" => Self::Ec(Hash::Sha1),
            "1.2.840.10045.4.3.2" => Self::Ec(Hash::Sha256),
            "1.2.840.10045.4.3.3" => Self::Ec(Hash::Sha384),
            "1.2.840.10045.4.3.4" => Self::Ec(Hash::Sha512),
            _ => return None,
        })
    }
    pub fn hash(self) -> Hash {
        match self {
            Self::Rsa(h) | Self::Pss(h, _) | Self::Ec(h) => h,
        }
    }
}

const RSA: &str = "1.2.840.113549.1.1.1";
const EC: &str = "1.2.840.10045.2.1";
const P256: &str = "1.2.840.10045.3.1.7";
const P384: &str = "1.3.132.0.34";
const P521: &str = "1.3.132.0.35";

fn rsa_method(h: Hash) -> rsa::Pkcs1v15Sign {
    let whole = seq(&[&method(h.id(), true), &der::octets(&vec![0; h.len()])]);
    rsa::Pkcs1v15Sign { hash_len: Some(h.len()), prefix: whole[..whole.len() - h.len()].into() }
}

fn big(b: &[u8]) -> rsa::BoxedUint {
    rsa::BoxedUint::from_be_slice_vartime(b)
}

/// Does the signature belong to this digest and key? `key` is the whole description of a public key.
pub fn fits(key: &[u8], how: Scheme, digest: &[u8], sig: &[u8]) -> bool {
    run(key, how, digest, sig).is_some()
}
fn run(key: &[u8], how: Scheme, digest: &[u8], sig: &[u8]) -> Option<()> {
    let k = Der::one(key)?;
    let (alg, bits) = (k.kid(0)?, k.kid(1)?.is(BITS)?.bits());
    let ids: Vec<String> = alg.kids().iter().map(|k| k.oid()).collect();
    match (ids.first()?.as_str(), how) {
        (RSA | "1.2.840.113549.1.1.10", Scheme::Rsa(_) | Scheme::Pss(..)) => {
            let n = Der::one(bits)?;
            let (n, e) = (n.kid(0)?.uint(), n.kid(1)?.uint());
            if n.len() < 64 || n.len() > 1024 || e.is_empty() || e.len() > 8 || sig.len() > n.len() {
                return None;
            }
            let pk = rsa::PublicKey::new_with_size_limits(big(n), big(e), 500..=8192).ok()?;
            // Leading zeros are sometimes left out.
            let mut s = vec![0; n.len() - sig.len()];
            s.extend(sig);
            match how {
                Scheme::Rsa(h) => pk.verify(rsa_method(h), digest, &s).ok(),
                Scheme::Pss(h, salt) => match h {
                    Hash::Sha1 => pk.verify(rsa::Pss::<sha1::Sha1>::new_with_salt(salt), digest, &s).ok(),
                    Hash::Sha256 => pk.verify(rsa::Pss::<sha2::Sha256>::new_with_salt(salt), digest, &s).ok(),
                    Hash::Sha384 => pk.verify(rsa::Pss::<sha2::Sha384>::new_with_salt(salt), digest, &s).ok(),
                    Hash::Sha512 => pk.verify(rsa::Pss::<sha2::Sha512>::new_with_salt(salt), digest, &s).ok(),
                    Hash::Md5 => None,
                },
                Scheme::Ec(_) => None,
            }
        }
        (EC, Scheme::Ec(_)) => {
            let s = Der::one(sig)?.is(SEQ)?;
            let (r, s) = (s.kid(0)?.uint(), s.kid(1)?.uint());
            let both = |n: usize| -> Option<Vec<u8>> {
                if r.len() > n || s.len() > n {
                    return None;
                }
                let mut v = vec![0; 2 * n];
                v[n - r.len()..n].copy_from_slice(r);
                v[2 * n - s.len()..].copy_from_slice(s);
                Some(v)
            };
            use p256::ecdsa::signature::hazmat::PrehashVerifier;
            match ids.get(1)?.as_str() {
                P256 => {
                    let s = p256::ecdsa::Signature::from_slice(&both(32)?).ok()?;
                    p256::ecdsa::VerifyingKey::from_sec1_bytes(bits).ok()?.verify_prehash(digest, &s).ok()
                }
                P384 => {
                    let s = p384::ecdsa::Signature::from_slice(&both(48)?).ok()?;
                    p384::ecdsa::VerifyingKey::from_sec1_bytes(bits).ok()?.verify_prehash(digest, &s).ok()
                }
                P521 => {
                    let s = p521::ecdsa::Signature::from_slice(&both(66)?).ok()?;
                    p521::ecdsa::VerifyingKey::from_sec1_bytes(bits).ok()?.verify_prehash(digest, &s).ok()
                }
                _ => None,
            }
        }
        _ => None,
    }
}

// ---- Certificates ------------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq)]
pub struct Cert {
    pub der: Vec<u8>,
    pub serial: Vec<u8>,
    /// Whole names as they stand in the certificate.
    pub issuer: Vec<u8>,
    pub subject: Vec<u8>,
    pub from: i64,
    pub to: i64,
    /// The description of the public key.
    pub key: Vec<u8>,
    /// May sign other certificates. Unknown for very old ones.
    pub ca: Option<bool>,
    usage: Option<u8>,
    pub uses: Vec<String>,
    /// Marks of this key and that of the issuer.
    pub mark: Option<Vec<u8>>,
    pub issuer_mark: Option<Vec<u8>>,
    mails: Vec<String>,
    signed: (usize, usize),
}

impl std::fmt::Debug for Cert {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cert({} by {})", self.name(), self.issuer_name())
    }
}

/// What the numbers in names mean.
const NAMES: [(&str, &str); 9] = [
    ("2.5.4.3", "Name"),
    ("1.2.840.113549.1.9.1", "Email"),
    ("2.5.4.10", "Organization"),
    ("2.5.4.11", "Department"),
    ("2.5.4.12", "Title"),
    ("2.5.4.7", "City"),
    ("2.5.4.8", "State"),
    ("2.5.4.6", "Country"),
    ("2.5.4.5", "Serial number of the person"),
];

/// The parts of a name: the number of the kind, and the words.
fn name_parts(n: &[u8]) -> Vec<(String, String)> {
    let Some(n) = Der::one(n) else { return vec![] };
    n.kids().iter().flat_map(|s| s.kids()).filter_map(|a| Some((a.kid(0)?.oid(), a.kid(1)?.text().trim().to_string()))).filter(|p| !p.1.is_empty()).collect()
}
fn short_name(n: &[u8]) -> String {
    let p = name_parts(n);
    let get = |k: &str| p.iter().find(|p| p.0 == k).map(|p| p.1.clone());
    get("2.5.4.3").or_else(|| match (get("2.5.4.42"), get("2.5.4.4")) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        _ => None,
    }).or_else(|| get("2.5.4.10")).or_else(|| get("2.5.4.11")).or_else(|| get("1.2.840.113549.1.9.1")).unwrap_or_else(|| "Unknown".into())
}

impl Cert {
    pub fn read(b: &[u8]) -> Option<Self> {
        let d = Der::one(b)?.is(SEQ)?;
        let top = d.kids();
        let tbs = top.first()?.is(SEQ)?;
        let mut k = tbs.kids().into_iter().peekable();
        if k.peek()?.tag == 0xa0 {
            k.next();
        }
        let serial = k.next()?.is(der::INT)?.body.to_vec();
        k.next()?;
        let issuer = k.next()?.all.to_vec();
        let when = k.next()?;
        let subject = k.next()?.all.to_vec();
        let key = k.next()?.is(SEQ)?.all.to_vec();
        let mut c = Self {
            der: d.all.to_vec(),
            serial,
            issuer,
            subject,
            from: when.kid(0)?.time()?,
            to: when.kid(1)?.time()?,
            key,
            ca: None,
            usage: None,
            uses: vec![],
            mark: None,
            issuer_mark: None,
            mails: vec![],
            signed: (tbs.all.as_ptr() as usize - d.all.as_ptr() as usize, tbs.all.len()),
        };
        for x in k.filter(|x| x.tag == 0xa3).flat_map(|x| x.kids()).flat_map(|x| x.kids()) {
            let v = x.kids();
            let (Some(id), Some(body)) = (v.first(), v.last().filter(|l| l.tag == OCTETS)) else { continue };
            let Some(body) = Der::one(body.body) else { continue };
            match id.oid().as_str() {
                "2.5.29.19" => c.ca = Some(body.kid(0).is_some_and(|k| k.tag == 1 && k.body != [0])),
                "2.5.29.15" => c.usage = body.bits().first().copied(),
                "2.5.29.37" => c.uses = body.kids().iter().map(|k| k.oid()).collect(),
                "2.5.29.14" => c.mark = Some(body.body.to_vec()),
                "2.5.29.35" => c.issuer_mark = body.part(0).map(|p| p.body.to_vec()),
                "2.5.29.17" => c.mails = body.kids().iter().filter(|k| k.tag == 0x81).map(|k| k.text()).collect(),
                _ => {}
            }
        }
        Some(c)
    }
    /// All certificates in a file, which may be text or bytes, or a bundle of them.
    pub fn read_all(b: &[u8]) -> Vec<Self> {
        let p = der::pem(b);
        if !p.is_empty() {
            return p.iter().flat_map(|p| if p.0.contains("PKCS7") { bundle(&p.1) } else { Self::read(&p.1).into_iter().collect() }).collect();
        }
        Self::read(b).map_or_else(|| bundle(b), |c| vec![c])
    }
    pub fn name(&self) -> String {
        short_name(&self.subject)
    }
    pub fn issuer_name(&self) -> String {
        short_name(&self.issuer)
    }
    pub fn email(&self) -> Option<String> {
        self.mails.first().cloned().or_else(|| name_parts(&self.subject).into_iter().find(|p| p.0 == "1.2.840.113549.1.9.1").map(|p| p.1))
    }
    pub fn is_own(&self) -> bool {
        self.issuer == self.subject && self.signed_by(self)
    }
    /// Meant for signing documents: nothing in it says otherwise.
    pub fn can_sign(&self) -> bool {
        self.usage.is_none_or(|u| u & 0xc0 != 0)
    }
    pub fn print(&self) -> [u8; 32] {
        crate::crypt::sha256(&[&self.der])
    }
    pub fn is_rsa(&self) -> bool {
        Der::one(&self.key).and_then(|k| k.kid(0)?.kid(0)).is_some_and(|k| k.oid() == RSA)
    }
    fn key_title(&self) -> String {
        let go = || -> Option<String> {
            let k = Der::one(&self.key)?;
            let ids: Vec<String> = k.kid(0)?.kids().iter().map(|k| k.oid()).collect();
            Some(match (ids.first()?.as_str(), ids.get(1).map(String::as_str)) {
                (RSA, _) => format!("RSA, {} bits", Der::one(k.kid(1)?.bits())?.kid(0)?.uint().len() * 8),
                (EC, Some(P256)) => "Elliptic curve P-256".into(),
                (EC, Some(P384)) => "Elliptic curve P-384".into(),
                (EC, Some(P521)) => "Elliptic curve P-521".into(),
                (id, _) => id.to_string(),
            })
        };
        go().unwrap_or_default()
    }
    /// Is this certificate signed with the key of `by`?
    pub fn signed_by(&self, by: &Cert) -> bool {
        let go = || -> Option<bool> {
            let k = Der::one(&self.der)?.kids();
            let how = Scheme::read(k.get(1)?, None)?;
            let part = self.der.get(self.signed.0..self.signed.0 + self.signed.1)?;
            Some(fits(&by.key, how, &how.hash().run(&[part]), k.get(2)?.bits()))
        };
        self.issuer == by.subject && go() == Some(true)
    }
    /// Everything worth showing, with its title.
    pub fn facts(&self, date: &dyn Fn(i64) -> String) -> Vec<(String, String)> {
        let mut v = vec![];
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ");
        let p = name_parts(&self.subject);
        for (id, t) in NAMES {
            for x in p.iter().filter(|p| p.0 == id) {
                v.push((t.to_string(), x.1.clone()));
            }
        }
        for m in &self.mails {
            if !v.iter().any(|x| x.1 == *m) {
                v.push(("Email".into(), m.clone()));
            }
        }
        v.push(("Issued by".into(), if self.is_own() { "The person themselves".into() } else {
            let p = name_parts(&self.issuer);
            let org = p.iter().find(|p| p.0 == "2.5.4.10").map(|p| p.1.clone());
            match org {
                Some(o) if o != self.issuer_name() => format!("{}, {o}", self.issuer_name()),
                _ => self.issuer_name(),
            }
        }));
        v.push(("Valid".into(), format!("{} to {}", date(self.from), date(self.to))));
        v.push(("Key".into(), self.key_title()));
        v.push(("Serial number".into(), hex(&self.serial)));
        v.push(("Fingerprint (SHA-256)".into(), hex(&self.print())));
        v
    }
}

/// Certificates in a bundle without a signature.
fn bundle(b: &[u8]) -> Vec<Cert> {
    let go = || -> Option<Vec<Cert>> {
        let b = settled(b)?;
        let d = Der::one(&b)?;
        if d.kid(0)?.oid() != "1.2.840.113549.1.7.2" {
            return None;
        }
        Some(d.part(0)?.kid(0)?.part(0)?.kids().iter().filter_map(|c| Cert::read(c.all)).collect())
    };
    go().unwrap_or_default()
}

// ---- From a signer to someone who is known ------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trust {
    /// The chain ends at someone this computer knows, or the user said so.
    Known,
    /// Made by the signer: it says nothing about who that is.
    Own,
    /// Nobody known has signed for this one.
    Unknown,
}

/// The way from a certificate up to its root. `known` are the roots, `mine` those the user trusts.
pub fn chain(c: &Cert, others: &[Cert], known: &[Cert], mine: &[Cert]) -> (Vec<Cert>, Trust) {
    let mut path = vec![c.clone()];
    if mine.contains(c) {
        return (path, Trust::Known);
    }
    for _ in 0..12 {
        let last = path.last().expect("not empty");
        if last.issuer == last.subject {
            let t = if known.contains(last) || mine.contains(last) { Trust::Known } else if path.len() == 1 { Trust::Own } else { Trust::Unknown };
            return (path, t);
        }
        if let Some(r) = known.iter().chain(mine).find(|r| last.signed_by(r)) {
            path.push(r.clone());
            return (path, Trust::Known);
        }
        let next = others.iter().find(|o| o.ca != Some(false) && !path.contains(o) && last.signed_by(o));
        match next {
            Some(n) if mine.contains(n) => {
                path.push(n.clone());
                return (path, Trust::Known);
            }
            Some(n) => path.push(n.clone()),
            None => break,
        }
    }
    (path, Trust::Unknown)
}

// ---- Keys --------------------------------------------------------------------------------

#[derive(Clone)]
pub enum Key {
    Rsa(Box<rsa::PrivateKey>),
    P256(p256::ecdsa::SigningKey),
    P384(p384::ecdsa::SigningKey),
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key")
    }
}

impl Key {
    pub fn new() -> Self {
        Self::Rsa(Box::new(rsa::PrivateKey::new(&mut getrandom::SysRng, 2048).expect("random numbers")))
    }
    /// The usual wrapping of private keys, or the older bare ones.
    pub fn read(b: &[u8]) -> Option<Self> {
        let d = Der::one(b)?.is(SEQ)?;
        let k = d.kids();
        if k.get(1)?.tag == SEQ {
            let ids: Vec<String> = k[1].kids().iter().map(|k| k.oid()).collect();
            let body = k.get(2)?.is(OCTETS)?.body;
            return match ids.first()?.as_str() {
                RSA => Self::rsa(body),
                EC => Self::ec(ids.get(1)?, Der::one(body)?.kid(1)?.is(OCTETS)?.body),
                _ => None,
            };
        }
        // `EC PRIVATE KEY` names its curve after the number.
        if k[1].tag == OCTETS {
            return Self::ec(&d.part(0)?.kid(0)?.oid(), k[1].body);
        }
        Self::rsa(b)
    }
    fn rsa(b: &[u8]) -> Option<Self> {
        let k = Der::one(b)?.kids();
        let n = |i: usize| k.get(i).map(|k| big(k.uint()));
        Some(Self::Rsa(Box::new(rsa::PrivateKey::from_components(n(1)?, n(2)?, n(3)?, vec![n(4)?, n(5)?]).ok()?)))
    }
    fn ec(curve: &str, d: &[u8]) -> Option<Self> {
        match curve {
            P256 => p256::ecdsa::SigningKey::from_slice(d).ok().map(Self::P256),
            P384 => p384::ecdsa::SigningKey::from_slice(d).ok().map(Self::P384),
            _ => None,
        }
    }
    /// The description of the public key.
    pub fn public(&self) -> Vec<u8> {
        use rsa::traits::PublicKeyParts;
        match self {
            Self::Rsa(k) => seq(&[&method(RSA, true), &der::bits(&seq(&[&uint(&k.n_bytes()), &uint(&k.e_bytes())]))]),
            Self::P256(k) => seq(&[&seq(&[&oid(EC), &oid(P256)]), &der::bits(k.verifying_key().to_sec1_point(false).as_bytes())]),
            Self::P384(k) => seq(&[&seq(&[&oid(EC), &oid(P384)]), &der::bits(k.verifying_key().to_sec1_point(false).as_bytes())]),
        }
    }
    /// The key as it is kept in files, without protection.
    fn write(&self) -> Vec<u8> {
        use rsa::traits::{PrivateKeyParts, PublicKeyParts};
        let (alg, body) = match self {
            Self::Rsa(k) => {
                let p = |b: &rsa::BoxedUint| uint(&b.to_be_bytes());
                let q = k.primes();
                let turn = k.crt_coefficient().expect("two primes");
                let b = seq(&[
                    &der::num(0), &uint(&k.n_bytes()), &uint(&k.e_bytes()), &p(k.d()), &p(&q[0]), &p(&q[1]),
                    &p(k.dp().expect("worked out")), &p(k.dq().expect("worked out")), &p(&turn),
                ]);
                (method(RSA, true), b)
            }
            Self::P256(k) => (seq(&[&oid(EC), &oid(P256)]), seq(&[&der::num(1), &der::octets(&k.to_bytes())])),
            Self::P384(k) => (seq(&[&oid(EC), &oid(P384)]), seq(&[&der::num(1), &der::octets(&k.to_bytes())])),
        };
        seq(&[&der::num(0), &alg, &der::octets(&body)])
    }
    /// Sign a digest made with SHA-256.
    pub fn sign(&self, digest: &[u8]) -> Result<Vec<u8>, String> {
        use p256::ecdsa::signature::hazmat::PrehashSigner;
        let two = |b: &[u8]| {
            let (r, s) = b.split_at(b.len() / 2);
            seq(&[&uint(r), &uint(s)])
        };
        let bad = |e: &dyn std::fmt::Display| format!("The key did not work: {e}.");
        match self {
            Self::Rsa(k) => k.sign(rsa_method(Hash::Sha256), digest).map_err(|e| bad(&e)),
            Self::P256(k) => {
                let s: p256::ecdsa::Signature = k.sign_prehash(digest).map_err(|e| bad(&e))?;
                Ok(two(&s.to_bytes()))
            }
            Self::P384(k) => {
                let s: p384::ecdsa::Signature = k.sign_prehash(digest).map_err(|e| bad(&e))?;
                Ok(two(&s.to_bytes()))
            }
        }
    }
    /// The name of the way `sign` works.
    pub fn how(cert: &Cert) -> Vec<u8> {
        if cert.is_rsa() { method("1.2.840.113549.1.1.11", true) } else { method("1.2.840.10045.4.3.2", false) }
    }
}

/// A person, as asked for a new certificate.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Person {
    pub name: String,
    pub email: String,
    pub company: String,
    /// Two letters.
    pub country: String,
}

/// A certificate that the person signs for themselves.
pub fn own_cert(who: &Person, key: &Key, from: i64, to: i64) -> Result<Cert, String> {
    let part = |id: &str, tag: u8, t: &str| tlv(der::SET, &seq(&[&oid(id), &tlv(tag, t.trim().as_bytes())]));
    let mut n = vec![];
    if who.country.trim().len() == 2 {
        n.extend(part("2.5.4.6", 19, &who.country.to_uppercase()));
    }
    if !who.company.trim().is_empty() {
        n.extend(part("2.5.4.10", 12, &who.company));
    }
    n.extend(part("2.5.4.3", 12, &who.name));
    let mail = who.email.trim();
    if !mail.is_empty() && mail.is_ascii() {
        n.extend(part("1.2.840.113549.1.9.1", 22, mail));
    }
    let n = tlv(SEQ, &n);
    let public = key.public();
    let mark = Hash::Sha1.run(&[Der::one(&public).and_then(|k| Some(k.kid(1)?.bits())).unwrap_or(&[])]);
    let ext = |id: &str, must: bool, body: &[u8]| {
        let (o, b) = (oid(id), der::octets(body));
        if must { seq(&[&o, &der::yes(), &b]) } else { seq(&[&o, &b]) }
    };
    let mut x = vec![
        // To sign, and to stand by it.
        ext("2.5.29.15", true, &[3, 2, 6, 0xc0]),
        // Mail, documents of Adobe programs, documents of Microsoft programs.
        ext("2.5.29.37", false, &seq(&[&oid("1.3.6.1.5.5.7.3.4"), &oid("1.2.840.113583.1.1.5"), &oid("1.3.6.1.4.1.311.10.3.12")])),
        ext("2.5.29.14", false, &der::octets(&mark)),
        ext("2.5.29.35", false, &seq(&[&tlv(0x80, &mark)])),
    ];
    if !mail.is_empty() && mail.is_ascii() {
        x.push(ext("2.5.29.17", false, &seq(&[&tlv(0x81, mail.as_bytes())])));
    }
    let how = if matches!(key, Key::Rsa(_)) { method("1.2.840.113549.1.1.11", true) } else { method("1.2.840.10045.4.3.2", false) };
    let mut serial = crate::crypt::random::<16>();
    serial[0] = serial[0] & 0x7f | 0x40;
    let body = seq(&[
        &around(0, &der::num(2)), &uint(&serial), &how, &n, &seq(&[&der::time(from), &der::time(to)]), &n, &public,
        &around(3, &tlv(SEQ, &x.concat())),
    ]);
    let sig = key.sign(&crate::crypt::sha256(&[&body]))?;
    Cert::read(&seq(&[&body, &how, &der::bits(&sig)])).ok_or_else(|| "The certificate could not be made.".into())
}

// ---- Files with a key and its certificates (.p12, .pfx) -----------------------------------

const DATA: &str = "1.2.840.113549.1.7.1";
const LOCKED: &str = "1.2.840.113549.1.7.6";
const PBES2: &str = "1.2.840.113549.1.5.13";
const PBKDF2: &str = "1.2.840.113549.1.5.12";
const AES256: &str = "2.16.840.1.101.3.4.1.42";

/// Someone who can sign: the key, its certificate, and those above it.
#[derive(Clone, Debug)]
pub struct Bearer {
    pub key: Key,
    pub cert: Cert,
    pub chain: Vec<Cert>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum P12Error {
    Password,
    Bad,
    NoKey,
}

/// The older way from a password to a key, by RFC 7292.
fn stretch(h: Hash, pw: &[u8], salt: &[u8], id: u8, rounds: usize, want: usize) -> Vec<u8> {
    let v = if matches!(h, Hash::Sha384 | Hash::Sha512) { 128 } else { 64 };
    let fill = |b: &[u8]| -> Vec<u8> { if b.is_empty() { vec![] } else { b.iter().copied().cycle().take(b.len().div_ceil(v) * v).collect() } };
    let mut i = fill(salt);
    i.extend(fill(pw));
    let d = vec![id; v];
    let mut out = vec![];
    while out.len() < want {
        let mut a = h.run(&[&d, &i]);
        for _ in 1..rounds {
            a = h.run(&[&a]);
        }
        let b: Vec<u8> = a.iter().copied().cycle().take(v).collect();
        for c in i.chunks_exact_mut(v) {
            let mut carry = 1u32;
            for (x, y) in c.iter_mut().rev().zip(b.iter().rev()) {
                carry += *x as u32 + *y as u32;
                *x = carry as u8;
                carry >>= 8;
            }
        }
        out.extend(a);
    }
    out.truncate(want);
    out
}

fn pbkdf2(h: Hash, pw: &[u8], salt: &[u8], rounds: usize, want: usize) -> Vec<u8> {
    let mut out = vec![];
    for n in 1u32.. {
        let mut u = h.hmac(pw, &[salt, &n.to_be_bytes()]);
        let mut t = u.clone();
        for _ in 1..rounds {
            u = h.hmac(pw, &[&u]);
            t.iter_mut().zip(&u).for_each(|(t, u)| *t ^= u);
        }
        out.extend(t);
        if out.len() >= want {
            break;
        }
    }
    out.truncate(want);
    out
}

fn uncbc<C: BlockCipherDecrypt + BlockSizeUser>(c: &C, iv: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let n = C::block_size();
    if iv.len() != n || data.is_empty() || !data.len().is_multiple_of(n) {
        return None;
    }
    let mut prev = iv.to_vec();
    let mut out = Vec::with_capacity(data.len());
    for b in data.chunks_exact(n) {
        let mut x = Block::<C>::try_from(b).ok()?;
        c.decrypt_block(&mut x);
        out.extend(x.iter().zip(&prev).map(|(a, b)| a ^ b));
        prev = b.to_vec();
    }
    // The end says how much was added to fill the last block.
    let k = *out.last()? as usize;
    if k == 0 || k > n || out[out.len() - k..].iter().any(|b| *b as usize != k) {
        return None;
    }
    out.truncate(out.len() - k);
    Some(out)
}

const MOST_ROUNDS: usize = 20_000_000;

fn unlock(alg: &Der, data: &[u8], pw: &str) -> Option<Vec<u8>> {
    let k = alg.kids();
    let id = k.first()?.oid();
    let p = k.get(1)?;
    if id == PBES2 {
        let (kdf, enc) = (p.kid(0)?, p.kid(1)?);
        if kdf.kid(0)?.oid() != PBKDF2 {
            return None;
        }
        let q = kdf.kid(1)?.kids();
        let (salt, rounds) = (q.first()?.body, usize::try_from(q.get(1)?.small()?).ok()?);
        if rounds > MOST_ROUNDS {
            return None;
        }
        let h = match q.iter().skip(2).find(|q| q.tag == SEQ).and_then(|q| q.kid(0)).map(|q| q.oid()).as_deref() {
            None | Some("1.2.840.113549.2.7") => Hash::Sha1,
            Some("1.2.840.113549.2.9") => Hash::Sha256,
            Some("1.2.840.113549.2.10") => Hash::Sha384,
            Some("1.2.840.113549.2.11") => Hash::Sha512,
            _ => return None,
        };
        let iv = enc.kid(1)?.body;
        let key = |n| pbkdf2(h, pw.as_bytes(), salt, rounds, n);
        return match enc.kid(0)?.oid().as_str() {
            "2.16.840.1.101.3.4.1.2" => uncbc(&aes::Aes128::new_from_slice(&key(16)).ok()?, iv, data),
            "2.16.840.1.101.3.4.1.22" => uncbc(&aes::Aes192::new_from_slice(&key(24)).ok()?, iv, data),
            AES256 => uncbc(&aes::Aes256::new_from_slice(&key(32)).ok()?, iv, data),
            "1.2.840.113549.3.7" => uncbc(&des::TdesEde3::new_from_slice(&key(24)).ok()?, iv, data),
            _ => None,
        };
    }
    let (salt, rounds) = (p.kid(0)?.body, usize::try_from(p.kid(1)?.small()?).ok()?);
    if rounds > MOST_ROUNDS {
        return None;
    }
    let wide = wide(pw);
    let part = |id: u8, n: usize| stretch(Hash::Sha1, &wide, salt, id, rounds, n);
    match id.as_str() {
        "1.2.840.113549.1.12.1.3" => uncbc(&des::TdesEde3::new_from_slice(&part(1, 24)).ok()?, &part(2, 8), data),
        "1.2.840.113549.1.12.1.4" => uncbc(&des::TdesEde2::new_from_slice(&part(1, 16)).ok()?, &part(2, 8), data),
        "1.2.840.113549.1.12.1.5" => uncbc(&rc2::Rc2::new_with_eff_key_len(&part(1, 16), 128), &part(2, 8), data),
        "1.2.840.113549.1.12.1.6" => uncbc(&rc2::Rc2::new_with_eff_key_len(&part(1, 5), 40), &part(2, 8), data),
        _ => None,
    }
}

/// Two bytes for each letter, and two zeros.
fn wide(pw: &str) -> Vec<u8> {
    pw.encode_utf16().chain([0]).flat_map(u16::to_be_bytes).collect()
}

impl Bearer {
    pub fn read_p12(b: &[u8], pw: &str) -> Result<Self, P12Error> {
        let b = settled(b).ok_or(P12Error::Bad)?;
        let top = Der::one(&b).and_then(|d| d.is(SEQ)).ok_or(P12Error::Bad)?;
        let k = top.kids();
        let safe = k.get(1).ok_or(P12Error::Bad)?;
        if safe.kid(0).is_none_or(|k| k.oid() != DATA) {
            return Err(P12Error::Bad);
        }
        let safe = safe.part(0).and_then(|p| p.kid(0)).ok_or(P12Error::Bad)?.octets();
        // The seal tells whether the password is right.
        if let Some(m) = k.get(2) {
            match seal_fits(m, &safe, pw) {
                Some(true) => {}
                Some(false) => return Err(P12Error::Password),
                None => return Err(P12Error::Bad),
            }
        }
        let parts = Der::one(&safe).ok_or(P12Error::Bad)?;
        let (mut keys, mut certs): (Vec<(Key, Vec<u8>)>, Vec<(Cert, Vec<u8>)>) = (vec![], vec![]);
        for c in parts.kids() {
            let body = match c.kid(0).map(|k| k.oid()).as_deref() {
                Some(DATA) => c.part(0).and_then(|p| p.kid(0)).map(|o| o.octets()),
                Some(LOCKED) => {
                    let go = || {
                        let e = c.part(0)?.kid(0)?.kid(1)?;
                        let data = e.part(0)?.octets();
                        let data = if data.is_empty() { e.part(0)?.body.to_vec() } else { data };
                        unlock(&e.kid(1)?, &data, pw)
                    };
                    Some(go().ok_or(P12Error::Password)?)
                }
                _ => None,
            };
            if let Some(b) = body {
                bags(&b, pw, &mut keys, &mut certs, 0);
            }
        }
        let (key, _) = keys.into_iter().next().ok_or(P12Error::NoKey)?;
        let public = key.public();
        let at = certs.iter().position(|c| c.0.key == public).ok_or(P12Error::NoKey)?;
        let cert = certs.remove(at).0;
        let others: Vec<Cert> = certs.into_iter().map(|c| c.0).collect();
        let (mut chain, _) = chain(&cert, &others, &[], &[]);
        chain.remove(0);
        Ok(Self { key, cert, chain })
    }

    /// A file that Acrobat, Windows and the Mac can read, locked with a password.
    pub fn write_p12(&self, pw: &str) -> Vec<u8> {
        const ROUNDS: usize = 100_000;
        let lock = |data: &[u8]| -> (Vec<u8>, Vec<u8>) {
            let (salt, iv) = (crate::crypt::random::<16>(), crate::crypt::random::<16>());
            let key = pbkdf2(Hash::Sha256, pw.as_bytes(), &salt, ROUNDS, 32);
            let alg = seq(&[&oid(PBES2), &seq(&[
                &seq(&[&oid(PBKDF2), &seq(&[&der::octets(&salt), &der::num(ROUNDS as u64), &method("1.2.840.113549.2.9", true)])]),
                &seq(&[&oid(AES256), &der::octets(&iv)]),
            ])]);
            (alg, crate::crypt::aes256_filled(&key, iv, data))
        };
        let mark = Hash::Sha1.run(&[&self.cert.der]);
        let label: Vec<u8> = self.cert.name().encode_utf16().flat_map(u16::to_be_bytes).collect();
        let tags = der::set(vec![
            seq(&[&oid("1.2.840.113549.1.9.20"), &der::set(vec![tlv(30, &label)])]),
            seq(&[&oid("1.2.840.113549.1.9.21"), &der::set(vec![der::octets(&mark)])]),
        ]);
        let mut bags = vec![];
        for (i, c) in std::iter::once(&self.cert).chain(&self.chain).enumerate() {
            let v = seq(&[&oid("1.2.840.113549.1.9.22.1"), &around(0, &der::octets(&c.der))]);
            let id = oid("1.2.840.113549.1.12.10.1.3");
            bags.extend(if i == 0 { seq(&[&id, &around(0, &v), &tags]) } else { seq(&[&id, &around(0, &v)]) });
        }
        let (alg, data) = lock(&tlv(SEQ, &bags));
        let certs = seq(&[&oid(LOCKED), &around(0, &seq(&[&der::num(0), &seq(&[&oid(DATA), &alg, &tlv(0x80, &data)])]))]);
        let (alg, data) = lock(&self.key.write());
        let key = seq(&[&oid("1.2.840.113549.1.12.10.1.2"), &around(0, &seq(&[&alg, &der::octets(&data)])), &tags]);
        let plain = |b: &[u8]| seq(&[&oid(DATA), &around(0, &der::octets(b))]);
        let safe = seq(&[&certs, &plain(&seq(&[&key]))]);
        let salt = crate::crypt::random::<16>();
        let mac = Hash::Sha256.hmac(&stretch(Hash::Sha256, &wide(pw), &salt, 3, ROUNDS, 32), &[&safe]);
        let mac = seq(&[&seq(&[&method(Hash::Sha256.id(), true), &der::octets(&mac)]), &der::octets(&salt), &der::num(ROUNDS as u64)]);
        seq(&[&der::num(3), &plain(&safe), &mac])
    }
    pub fn sign(&self, digest: &[u8]) -> Result<Vec<u8>, String> {
        self.key.sign(digest)
    }
}

fn seal_fits(m: &Der, safe: &[u8], pw: &str) -> Option<bool> {
    let info = m.kid(0)?;
    let (alg, want) = (info.kid(0)?, info.kid(1)?.body);
    let id = alg.kid(0)?.oid();
    // The newer kind of seal names all its parts itself.
    if id == "1.2.840.113549.1.5.14" {
        let p = alg.kid(1)?;
        let q = p.kid(0)?.kid(1)?.kids();
        let rounds = usize::try_from(q.get(1)?.small()?).ok().filter(|r| *r <= MOST_ROUNDS)?;
        let of = |d: Option<Der>| match d.map(|d| d.oid()).as_deref() {
            Some("1.2.840.113549.2.10") => Hash::Sha384,
            Some("1.2.840.113549.2.11") => Hash::Sha512,
            Some("1.2.840.113549.2.9") => Hash::Sha256,
            _ => Hash::Sha1,
        };
        let n = q.iter().skip(2).find(|q| q.tag == der::INT).and_then(|n| n.small()).unwrap_or(32).clamp(16, 128) as usize;
        let key = pbkdf2(of(q.iter().skip(2).find(|q| q.tag == SEQ).and_then(|q| q.kid(0))), pw.as_bytes(), q.first()?.body, rounds, n);
        return Some(of(p.kid(1)?.kid(0)).hmac(&key, &[safe]) == want);
    }
    let h = Hash::of(&id)?;
    let salt = m.kid(1)?.body;
    let rounds = m.kid(2).map_or(Some(1), |r| usize::try_from(r.small()?).ok())?;
    if rounds > MOST_ROUNDS {
        return None;
    }
    let try_it = |w: &[u8]| h.hmac(&stretch(h, w, salt, 3, rounds, h.len()), &[safe]) == want;
    // An empty password is written in two ways.
    Some(try_it(&wide(pw)) || pw.is_empty() && try_it(&[]))
}

fn bags(b: &[u8], pw: &str, keys: &mut Vec<(Key, Vec<u8>)>, certs: &mut Vec<(Cert, Vec<u8>)>, depth: usize) {
    let Some(d) = Der::one(b) else { return };
    for bag in d.kids() {
        let (Some(id), Some(v)) = (bag.kid(0), bag.part(0).and_then(|p| p.kid(0))) else { continue };
        let mark = bag
            .kid(2)
            .and_then(|a| a.kids().into_iter().find(|a| a.kid(0).is_some_and(|k| k.oid() == "1.2.840.113549.1.9.21")))
            .and_then(|a| Some(a.kid(1)?.kid(0)?.body.to_vec()))
            .unwrap_or_default();
        match id.oid().as_str() {
            "1.2.840.113549.1.12.10.1.1" => keys.extend(Key::read(v.all).map(|k| (k, mark))),
            "1.2.840.113549.1.12.10.1.2" => {
                if let (Some(alg), Some(data)) = (v.kid(0), v.kid(1))
                    && let Some(k) = unlock(&alg, data.body, pw).and_then(|k| Key::read(&k))
                {
                    keys.push((k, mark));
                }
            }
            "1.2.840.113549.1.12.10.1.3" => {
                if let Some(c) = v.part(0).and_then(|p| p.kid(0)).and_then(|o| Cert::read(&o.octets())) {
                    certs.push((c, mark));
                }
            }
            "1.2.840.113549.1.12.10.1.6" if depth < 4 => bags(v.all, pw, keys, certs, depth + 1),
            _ => {}
        }
    }
}

/// A name in words for an `Err`.
impl std::fmt::Display for P12Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Password => "The password is not right.",
            Self::Bad => "This is not a digital ID file.",
            Self::NoKey => "The file holds certificates but no key to sign with.",
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// One key for all tests, as making one takes a moment.
    pub fn someone() -> &'static Bearer {
        static B: std::sync::OnceLock<Bearer> = std::sync::OnceLock::new();
        B.get_or_init(|| {
            let key = Key::new();
            let who = Person { name: "Jörg Test".into(), email: "joerg@example.com".into(), company: "Tests & Co".into(), country: "ae".into() };
            let cert = own_cert(&who, &key, 1_790_000_000, 1_950_000_000).unwrap();
            Bearer { key, cert, chain: vec![] }
        })
    }

    #[test]
    fn made_read_and_checked() {
        let b = someone();
        let c = &b.cert;
        assert_eq!((c.name().as_str(), c.email().as_deref()), ("Jörg Test", Some("joerg@example.com")));
        assert_eq!((c.from, c.to), (1_790_000_000, 1_950_000_000));
        assert!(c.is_own() && c.can_sign() && c.is_rsa());
        assert_eq!(chain(c, &[], &[], &[]).1, Trust::Own);
        assert_eq!(chain(c, &[], &[], std::slice::from_ref(c)).1, Trust::Known);
        // One changed letter in the name breaks it.
        let mut bad = c.der.clone();
        let at = bad.windows(4).position(|w| w == b"Test").unwrap();
        bad[at] = b'B';
        assert!(!Cert::read(&bad).unwrap().signed_by(&Cert::read(&bad).unwrap()));
        // Bytes cut off or spoiled anywhere give no panic.
        for n in 0..c.der.len() {
            let _ = Cert::read(&c.der[..n]);
            let mut x = c.der.clone();
            x[n] ^= 0xff;
            let _ = Cert::read(&x).map(|c| (c.name(), c.facts(&|t| t.to_string())));
        }
    }

    #[test]
    fn id_files() {
        let b = someone();
        let f = b.write_p12("Schlüssel 7");
        assert_eq!(Bearer::read_p12(&f, "nein").unwrap_err(), P12Error::Password);
        let r = Bearer::read_p12(&f, "Schlüssel 7").unwrap();
        assert_eq!(r.cert, b.cert);
        let d = crate::crypt::sha256(&[b"hello"]);
        let s = r.sign(&d).unwrap();
        assert!(fits(&b.cert.key, Scheme::Rsa(Hash::Sha256), &d, &s));
        assert!(!fits(&b.cert.key, Scheme::Rsa(Hash::Sha256), &crate::crypt::sha256(&[b"hallo"]), &s));
    }

    #[test]
    fn known_values() {
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        // RFC 6070 and RFC 7914.
        assert_eq!(hex(&pbkdf2(Hash::Sha1, b"password", b"salt", 2, 20)), "ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957");
        assert_eq!(hex(&pbkdf2(Hash::Sha256, b"passwd", b"salt", 1, 64))[..32], *"55ac046e56e3089fec1691c22544b605");
        // Published values for the older way.
        assert_eq!(
            hex(&stretch(Hash::Sha1, &wide("smeg"), &[0x0A, 0x58, 0xCF, 0x64, 0x53, 0x0D, 0x82, 0x3F], 1, 1, 24)),
            "8aaae6297b6cb04642ab5b077851284eb7128f1a2a7fbca3"
        );
    }

    #[test]
    fn curves() {
        let k = Key::P256(p256::ecdsa::SigningKey::from_slice(&[7; 32]).unwrap());
        let c = own_cert(&Person { name: "Curve".into(), ..Person::default() }, &k, 0, 4_000_000_000).unwrap();
        assert!(c.is_own() && !c.is_rsa());
        assert_eq!(c.to, 4_000_000_000);
        let b = Bearer { key: k, cert: c, chain: vec![] };
        assert_eq!(Bearer::read_p12(&b.write_p12(""), "").unwrap().cert, b.cert);
    }
}
