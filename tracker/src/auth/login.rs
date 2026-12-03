//! A started login, sealed into the browser's `kbl_login` cookie, so starting
//! one keeps nothing on the tracker. AES-256-GCM under a key derived from the
//! signing key: the browser can neither read nor change what it holds.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use ring::aead::{Aad, LessSafeKey, NONCE_LEN, Nonce};
use serde::{Deserialize, Serialize};

use super::jwt::Keys;

/// The HKDF info that keeps this key apart from any other derived later.
const INFO: &[u8] = b"kbl_login cookie v1";
/// Ties a sealed value to this use.
const AAD: &[u8] = b"kbl_login";
/// The longest cookie opened; a sealed login is about 1 KiB.
const MAX_COOKIE: usize = 4096;

#[derive(Serialize, Deserialize)]
pub(crate) struct Login {
    #[serde(rename = "p")]
    pub(crate) provider: String,
    #[serde(rename = "s")]
    pub(crate) state: String,
    #[serde(rename = "n")]
    pub(crate) nonce: String,
    #[serde(rename = "v")]
    pub(crate) verifier: String,
    #[serde(rename = "r")]
    pub(crate) return_to: String,
    #[serde(rename = "u")]
    pub(crate) until: u64,
}

/// Seals with the current key, opens with the current or a previous one, so
/// a login started just before a key rotation still finishes.
pub(crate) struct Sealer {
    keys: Vec<LessSafeKey>,
}

impl Sealer {
    pub(crate) fn new(keys: &Keys) -> Self {
        Self {
            keys: keys.derived(INFO),
        }
    }

    pub(crate) fn seal(&self, login: &Login) -> Option<String> {
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).ok()?;
        let mut data = serde_json::to_vec(login).ok()?;
        self.keys[0]
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(AAD),
                &mut data,
            )
            .ok()?;
        let mut out = nonce.to_vec();
        out.extend_from_slice(&data);
        Some(B64.encode(out))
    }

    pub(crate) fn open(&self, cookie: &str) -> Option<Login> {
        if cookie.len() > MAX_COOKIE {
            return None;
        }
        let raw = B64.decode(cookie).ok()?;
        if raw.len() < NONCE_LEN {
            return None;
        }
        let (nonce, sealed) = raw.split_at(NONCE_LEN);
        self.keys.iter().find_map(|key| {
            let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
            let mut data = sealed.to_vec();
            let plain = key.open_in_place(nonce, Aad::from(AAD), &mut data).ok()?;
            serde_json::from_slice(plain).ok()
        })
    }
}
