//! Encrypts secrets on disk for the current Windows user.

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::PCWSTR;

/// What a secret is for. Its bytes keep other programs of the same user from decrypting it with a
/// bare call, and one kind of secret from passing as another.
#[derive(Clone, Copy)]
pub struct Entropy(&'static [u8]);

pub const COOKIES: Entropy = Entropy(b"Fermata.YouTubeCookies.v1");
pub const API_KEY: Entropy = Entropy(b"Fermata.ModelApiKey.v1");

pub fn protect(plain: &[u8], entropy: Entropy) -> windows::core::Result<Vec<u8>> {
    let input = blob(plain);
    let entropy = blob(entropy.0);
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: Every blob points to a live buffer for the call, and `take` frees the output.
    unsafe {
        CryptProtectData(
            &raw const input,
            PCWSTR::null(),
            Some(&raw const entropy),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut output,
        )?;
        Ok(take(output))
    }
}

pub fn unprotect(sealed: &[u8], entropy: Entropy) -> windows::core::Result<Vec<u8>> {
    let input = blob(sealed);
    let entropy = blob(entropy.0);
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: As in `protect`.
    unsafe {
        CryptUnprotectData(
            &raw const input,
            None,
            Some(&raw const entropy),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut output,
        )?;
        Ok(take(output))
    }
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).expect("secrets are at most 4 MiB"),
        pbData: bytes.as_ptr().cast_mut(),
    }
}

/// Copies a blob that DPAPI allocated, then frees it.
unsafe fn take(blob: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    // SAFETY: DPAPI returned `cbData` bytes at `pbData`, allocated with LocalAlloc.
    unsafe {
        let bytes = std::slice::from_raw_parts(blob.pbData, blob.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(blob.pbData.cast())));
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_bytes_open_only_unchanged() {
        let sealed = protect(b"cookie file", COOKIES).unwrap();
        assert!(!sealed.windows(11).any(|window| window == b"cookie file"));
        assert_eq!(unprotect(&sealed, COOKIES).unwrap(), b"cookie file");
        assert!(unprotect(&sealed, API_KEY).is_err());
        let mut flipped = sealed;
        let last = flipped.len() - 1;
        flipped[last] ^= 1;
        assert!(unprotect(&flipped, COOKIES).is_err());
    }
}
