//! Checks an OpenPGP detached signature (RFC 9580) by one RSA key. Accepts only what yt-dlp
//! publishes: a single version 4 signature of a binary document, hashed with SHA-256 or SHA-512,
//! whose signed issuer fingerprint names the key. Refuses everything else.

use rsa::sha2::{Digest, Sha256, Sha512};
use rsa::traits::PublicKeyParts;
use rsa::{BoxedUint, Pkcs1v15Sign, PublicKey};

/// yt-dlp's signing key, `public.key` in yt-dlp's repository without its ASCII armor.
const YT_DLP: &[u8] = include_bytes!("yt-dlp.gpg");
/// `AC0CBBE6848D6A873464AF4E57CF65933B5A7581`.
const YT_DLP_FINGERPRINT: [u8; 20] = [
    0xAC, 0x0C, 0xBB, 0xE6, 0x84, 0x8D, 0x6A, 0x87, 0x34, 0x64, 0xAF, 0x4E, 0x57, 0xCF, 0x65, 0x93,
    0x3B, 0x5A, 0x75, 0x81,
];
const SIGNATURE: u8 = 2;
const PUBLIC_KEY: u8 = 6;
const RSA: u8 = 1;
const BINARY: u8 = 0;
const SHA256: u8 = 8;
const SHA512: u8 = 10;
const CREATED: u8 = 2;
const ISSUER_FINGERPRINT: u8 = 33;

pub struct Key {
    public: PublicKey,
    fingerprint: [u8; 20],
}

impl Key {
    pub fn yt_dlp() -> Self {
        Self::read(YT_DLP, YT_DLP_FINGERPRINT).expect("the pinned key is a version 4 RSA key")
    }

    /// Reads the first packet of a binary public key, which must be a version 4 RSA key.
    pub fn read(bytes: &[u8], fingerprint: [u8; 20]) -> Option<Self> {
        let (PUBLIC_KEY, body, _) = packet(bytes)? else {
            return None;
        };
        let mut key = Reader(body);
        let [4, _, _, _, _, RSA] = key.array()? else {
            return None;
        };
        let n = BoxedUint::from_be_slice_vartime(key.mpi()?);
        let e = BoxedUint::from_be_slice_vartime(key.mpi()?);
        Some(Self {
            public: PublicKey::new(n, e).ok()?,
            fingerprint,
        })
    }

    #[cfg(test)]
    pub fn new(public: PublicKey, fingerprint: [u8; 20]) -> Self {
        Self {
            public,
            fingerprint,
        }
    }

    /// Whether `signature` is this key's signature of `data`.
    pub fn verify(&self, data: &[u8], signature: &[u8]) -> Result<(), &'static str> {
        let (SIGNATURE, body, []) = packet(signature).ok_or("not an OpenPGP packet")? else {
            return Err("not one signature packet");
        };
        let mut reader = Reader(body);
        let [4, BINARY, RSA, hash] = reader.array().ok_or("truncated")? else {
            return Err("not a version 4 RSA signature of a binary document");
        };
        let hashed = reader.counted().ok_or("truncated")?;
        if !self.named_in(hashed)? {
            return Err("the signature does not name the pinned key");
        }
        let signed = &body[..body.len() - reader.0.len()];
        reader.counted().ok_or("truncated")?;
        let [left, right] = reader.array().ok_or("truncated")?;
        let value = reader.mpi().ok_or("truncated")?;
        if !reader.0.is_empty() {
            return Err("trailing bytes");
        }
        let (digest, scheme) = match hash {
            SHA256 => (
                digest::<Sha256>(data, signed)?,
                Pkcs1v15Sign::new::<Sha256>(),
            ),
            SHA512 => (
                digest::<Sha512>(data, signed)?,
                Pkcs1v15Sign::new::<Sha512>(),
            ),
            _ => return Err("an unsupported hash"),
        };
        if digest[..2] != [left, right] {
            return Err("the signed digest differs");
        }
        let size = self.public.size();
        if value.len() > size {
            return Err("the signature is larger than the key");
        }
        let mut padded = vec![0; size - value.len()];
        padded.extend_from_slice(value);
        self.public
            .verify(scheme, &digest, &padded)
            .map_err(|_| "the signature does not match")
    }

    /// Whether the hashed subpackets hold this key's fingerprint as the issuer. Refuses a critical
    /// subpacket other than the creation time and the issuer, which this check cannot honor.
    fn named_in(&self, mut subpackets: &[u8]) -> Result<bool, &'static str> {
        let mut named = false;
        while !subpackets.is_empty() {
            let mut reader = Reader(subpackets);
            let length = reader.length().ok_or("truncated")?;
            let subpacket = reader.take(length).ok_or("truncated")?;
            subpackets = reader.0;
            let (&kind, data) = subpacket.split_first().ok_or("an empty subpacket")?;
            match kind & 0x7f {
                ISSUER_FINGERPRINT => {
                    named |= data.split_first() == Some((&4, &self.fingerprint[..]));
                }
                CREATED => {}
                _ if kind & 0x80 != 0 => return Err("a critical subpacket"),
                _ => {}
            }
        }
        Ok(named)
    }
}

/// The tag, the body, and what follows the first packet of `bytes`. Takes both header formats
/// of RFC 9580 §4.2, without partial lengths.
fn packet(bytes: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let mut reader = Reader(bytes);
    let header = reader.byte()?;
    if header & 0x80 == 0 {
        return None;
    }
    let (tag, length) = if header & 0x40 == 0 {
        let length = match header & 3 {
            0 => usize::from(reader.byte()?),
            1 => usize::from(u16::from_be_bytes(reader.array()?)),
            2 => usize::try_from(u32::from_be_bytes(reader.array()?)).ok()?,
            _ => return None,
        };
        ((header >> 2) & 0x0f, length)
    } else {
        (header & 0x3f, reader.length()?)
    };
    let body = reader.take(length)?;
    Some((tag, body, reader.0))
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    /// Bytes after a two-octet count of them.
    fn counted(&mut self) -> Option<&'a [u8]> {
        let count = u16::from_be_bytes(self.array()?);
        self.take(usize::from(count))
    }

    /// A multiprecision integer: a two-octet count of bits, then its bytes.
    fn mpi(&mut self) -> Option<&'a [u8]> {
        let bits = u16::from_be_bytes(self.array()?);
        self.take(usize::from(bits).div_ceil(8))
    }

    /// A length in the one-, two-, or five-octet form of RFC 9580 §4.2.1. Partial lengths are
    /// refused.
    fn length(&mut self) -> Option<usize> {
        let first = self.byte()?;
        match first {
            0..192 => Some(usize::from(first)),
            192..224 => Some((usize::from(first - 192) << 8) + usize::from(self.byte()?) + 192),
            255 => usize::try_from(u32::from_be_bytes(self.array()?)).ok(),
            _ => None,
        }
    }
}

/// RFC 9580 §5.2.4: the hash of the data, the signed part of the packet, then a trailer.
fn digest<D: Digest>(data: &[u8], signed: &[u8]) -> Result<Vec<u8>, &'static str> {
    let length = u32::try_from(signed.len()).map_err(|_| "too long")?;
    Ok(D::new()
        .chain_update(data)
        .chain_update(signed)
        .chain_update([4, 0xff])
        .chain_update(length.to_be_bytes())
        .finalize()
        .to_vec())
}

#[cfg(test)]
pub mod tests {
    use rsa::{Generate, PrivateKey};

    use super::*;

    const SUMS: &[u8] = include_bytes!("fixtures/SHA2-256SUMS");
    const SUMS_SIGNATURE: &[u8] = include_bytes!("fixtures/SHA2-256SUMS.sig");

    /// Signs `data` as yt-dlp's release workflow does, with `key` named by `fingerprint`.
    pub fn sign(key: &PrivateKey, fingerprint: [u8; 20], data: &[u8]) -> Vec<u8> {
        let mut hashed = vec![5, CREATED, 0x65, 0, 0, 0, 22, ISSUER_FINGERPRINT, 4];
        hashed.extend_from_slice(&fingerprint);
        let mut signed = vec![4, BINARY, RSA, SHA512];
        signed.extend_from_slice(&u16::try_from(hashed.len()).unwrap().to_be_bytes());
        signed.extend_from_slice(&hashed);
        let digest = digest::<Sha512>(data, &signed).unwrap();
        let value = key.sign(Pkcs1v15Sign::new::<Sha512>(), &digest).unwrap();
        let mut body = signed;
        body.extend_from_slice(&[0, 0, digest[0], digest[1]]);
        body.extend_from_slice(&u16::try_from(value.len() * 8).unwrap().to_be_bytes());
        body.extend_from_slice(&value);
        let mut packet = vec![0xc2, 255];
        packet.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
        packet.extend_from_slice(&body);
        packet
    }

    #[test]
    fn a_real_nightly_verifies_against_the_pinned_key() {
        let key = Key::yt_dlp();
        assert_eq!(key.verify(SUMS, SUMS_SIGNATURE), Ok(()));
        let mut changed = SUMS.to_vec();
        changed[0] ^= 1;
        assert!(key.verify(&changed, SUMS_SIGNATURE).is_err());
        assert!(
            key.verify(SUMS, &SUMS_SIGNATURE[..SUMS_SIGNATURE.len() - 1])
                .is_err()
        );
        let other = Key {
            fingerprint: [0; 20],
            ..Key::yt_dlp()
        };
        assert_eq!(
            other.verify(SUMS, SUMS_SIGNATURE),
            Err("the signature does not name the pinned key")
        );
    }

    #[test]
    fn a_signature_by_another_key_is_refused() {
        let ours = PrivateKey::generate();
        let theirs = PrivateKey::generate();
        let key = Key::new(ours.to_public_key(), [7; 20]);
        assert_eq!(key.verify(b"sums", &sign(&ours, [7; 20], b"sums")), Ok(()));
        assert_eq!(
            key.verify(b"sums", &sign(&theirs, [7; 20], b"sums")),
            Err("the signature does not match")
        );
        assert!(
            key.verify(b"other", &sign(&ours, [7; 20], b"sums"))
                .is_err()
        );
    }
}
