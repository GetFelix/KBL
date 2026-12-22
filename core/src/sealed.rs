//! Sealed secrets: a connection's credential, pasted in the dashboard and
//! sealed in the browser to the public keys of the ingest workers that serve
//! it, so the tracker, its logs and its cache only ever hold ciphertext. See
//! [Where secrets live](../../docs/design/sources.md#where-secrets-live).
//!
//! The format works as age's X25519 recipients do: one random content key
//! seals the secret, and is wrapped once per recipient with a key derived
//! from an ephemeral X25519 exchange. Every key here is used once, so the
//! nonces are zero. The header (team, connection, version and the recipient
//! ids) is the associated data of every seal, so moving an envelope to
//! another connection or version, or adding or dropping a recipient, makes it
//! fail to open.
//!
//! Nothing here draws randomness: [`seal`] takes it from the caller, so the
//! crate still builds for the browser.

use std::collections::BTreeSet;
use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey as XPublic, StaticSecret};

/// The format version an envelope carries.
pub const SEALED_V1: u32 = 1;

/// Most bytes a sealed secret may hold: room for a GitHub App's private key.
pub const MAX_SECRET_BYTES: usize = 16 * 1024;

/// Most recipients one envelope may have. A worker group keeps no more keys.
pub const MAX_RECIPIENTS: usize = 16;

/// Most bytes an envelope may take as JSON.
pub const MAX_ENVELOPE_BYTES: usize = 64 * 1024;

/// What `kbl-ingest key` prints before the key id and public key.
pub const KEY_LINE_PREFIX: &str = "kbl-ingest-key";

const WRAP_INFO: &[u8] = b"kbl sealed v1 wrap";
const ID_DOMAIN: &[u8] = b"kbl ingest key v1";
const RESEAL_INFO: &[u8] = b"kbl sealed v1 reseal";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SealError {
    /// Not a public key: 32 bytes in base64, or the line `kbl-ingest key` prints.
    BadKey,
    /// The line names a key id that is not this public key's.
    KeyIdMismatch,
    /// The envelope does not parse or breaks a bound.
    BadEnvelope(&'static str),
    /// The secret is empty or longer than [`MAX_SECRET_BYTES`].
    BadSecret,
    /// No recipient, more than [`MAX_RECIPIENTS`], or one listed twice.
    BadRecipients,
    /// This key is not among the envelope's recipients.
    NotARecipient,
    /// The envelope did not open: altered, or sealed to another key.
    Unopenable,
}

impl fmt::Display for SealError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SealError::BadKey => f.write_str(
                "not a worker key: paste the line `kbl-ingest key` prints, or its base64 public key",
            ),
            SealError::KeyIdMismatch => {
                f.write_str("the key id on that line does not match its public key")
            }
            SealError::BadEnvelope(why) => write!(f, "not a sealed secret: {why}"),
            SealError::BadSecret => write!(
                f,
                "a secret is 1 to {MAX_SECRET_BYTES} bytes, and not only spaces"
            ),
            SealError::BadRecipients => write!(
                f,
                "a sealed secret has 1 to {MAX_RECIPIENTS} different worker keys"
            ),
            SealError::NotARecipient => f.write_str("this worker's key is not one it was sealed to"),
            SealError::Unopenable => {
                f.write_str("the sealed secret does not open: it was changed, or sealed to another key")
            }
        }
    }
}

impl std::error::Error for SealError {}

/// An ingest worker's X25519 public key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublicKey([u8; 32]);

impl PublicKey {
    pub fn from_bytes(b: [u8; 32]) -> Self {
        Self(b)
    }

    /// 32 bytes in standard base64.
    pub fn from_base64(s: &str) -> Result<Self, SealError> {
        let bytes = STANDARD.decode(s.trim()).map_err(|_| SealError::BadKey)?;
        let b: [u8; 32] = bytes.try_into().map_err(|_| SealError::BadKey)?;
        Ok(Self(b))
    }

    /// A public key, either bare base64 or the line `kbl-ingest key` prints:
    /// `kbl-ingest-key <id> <public>`. A line's id must be the key's own.
    pub fn parse(text: &str) -> Result<Self, SealError> {
        let words: Vec<&str> = text.split_whitespace().collect();
        match words[..] {
            [public] => Self::from_base64(public),
            [KEY_LINE_PREFIX, id, public] => {
                let key = Self::from_base64(public)?;
                if key.id() != id {
                    return Err(SealError::KeyIdMismatch);
                }
                Ok(key)
            }
            _ => Err(SealError::BadKey),
        }
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_base64(&self) -> String {
        STANDARD.encode(self.0)
    }

    /// `k` and 16 hex digits of the key's hash: short enough to name it in a
    /// record and a cache entry, long enough that nobody picks a key to match.
    pub fn id(&self) -> String {
        let hash = Sha256::new()
            .chain_update(ID_DOMAIN)
            .chain_update(self.0)
            .finalize();
        let hex: String = hash[..8].iter().map(|b| format!("{b:02x}")).collect();
        format!("k{hex}")
    }

    /// What a person compares with the worker's own output: the key's hash
    /// in groups of four hex digits, longer than the id.
    pub fn fingerprint(&self) -> String {
        let hash = Sha256::new()
            .chain_update(ID_DOMAIN)
            .chain_update(self.0)
            .finalize();
        let hex: String = hash[..16].iter().map(|b| format!("{b:02x}")).collect();
        hex.as_bytes()
            .chunks(4)
            .map(|c| std::str::from_utf8(c).unwrap_or_default())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Whether `text` is this key's fingerprint, as a person copied it.
    pub fn has_fingerprint(&self, text: &str) -> bool {
        normalize_fingerprint(text).is_some()
            && normalize_fingerprint(text) == normalize_fingerprint(&self.fingerprint())
    }

    /// The line `kbl-ingest key` prints and the dashboard takes.
    pub fn line(&self) -> String {
        format!("{KEY_LINE_PREFIX} {} {}", self.id(), self.to_base64())
    }
}

/// An ingest worker's private key. Zeroed when dropped.
pub struct SecretKey(StaticSecret);

impl SecretKey {
    pub fn from_bytes(b: [u8; 32]) -> Self {
        Self(StaticSecret::from(b))
    }

    /// The key file's text: 32 bytes in standard base64, on one line.
    pub fn from_base64(s: &str) -> Result<Self, SealError> {
        let bytes = STANDARD.decode(s.trim()).map_err(|_| SealError::BadKey)?;
        let b: [u8; 32] = bytes.try_into().map_err(|_| SealError::BadKey)?;
        Ok(Self::from_bytes(b))
    }

    pub fn to_base64(&self) -> String {
        STANDARD.encode(self.0.to_bytes())
    }

    pub fn public(&self) -> PublicKey {
        PublicKey(XPublic::from(&self.0).to_bytes())
    }
}

/// Shows the public key's id alone, so a key in a log or a panic is never
/// the secret.
impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SecretKey({})", self.public().id())
    }
}

/// One recipient: its key id, the ephemeral public key of its exchange, and
/// the content key wrapped to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipient {
    pub key: String,
    pub epk: String,
    pub wrapped: String,
}

/// A sealed secret as the tracker stores it and the worker fetches it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub v: u32,
    pub team: String,
    pub connection: String,
    /// The connection's secret version this value is for.
    pub version: u64,
    pub recipients: Vec<Recipient>,
    pub body: String,
}

impl Envelope {
    /// Parses and checks the bounds; opening is the only check of the seals.
    pub fn parse(text: &str) -> Result<Self, SealError> {
        if text.len() > MAX_ENVELOPE_BYTES {
            return Err(SealError::BadEnvelope("too long"));
        }
        let e: Envelope =
            serde_json::from_str(text).map_err(|_| SealError::BadEnvelope("not its JSON"))?;
        e.check()?;
        Ok(e)
    }

    pub fn check(&self) -> Result<(), SealError> {
        if self.v != SEALED_V1 {
            return Err(SealError::BadEnvelope("an unknown version"));
        }
        if self.team.is_empty() || self.connection.is_empty() || self.version == 0 {
            return Err(SealError::BadEnvelope("no team, connection or version"));
        }
        let keys = self.recipient_keys();
        if keys.is_empty() || keys.len() > MAX_RECIPIENTS || keys.len() != self.recipients.len() {
            return Err(SealError::BadRecipients);
        }
        for r in &self.recipients {
            let ok = decode_len(&r.epk, 32) && decode_len(&r.wrapped, 48);
            if !ok {
                return Err(SealError::BadEnvelope("a recipient's stanza is malformed"));
            }
        }
        let body = STANDARD
            .decode(&self.body)
            .map_err(|_| SealError::BadEnvelope("the body is not base64"))?;
        if body.len() < 17 || body.len() > MAX_SECRET_BYTES + 16 {
            return Err(SealError::BadEnvelope("the body is the wrong size"));
        }
        Ok(())
    }

    /// The key ids it is sealed to.
    pub fn recipient_keys(&self) -> BTreeSet<&str> {
        self.recipients.iter().map(|r| r.key.as_str()).collect()
    }

    /// The secret, opened with `key`.
    pub fn open(&self, key: &SecretKey) -> Result<Vec<u8>, SealError> {
        self.check()?;
        let id = key.public().id();
        let r = self
            .recipients
            .iter()
            .find(|r| r.key == id)
            .ok_or(SealError::NotARecipient)?;
        let aad = header(
            &self.team,
            &self.connection,
            self.version,
            self.recipient_keys(),
        );
        let epk: [u8; 32] = STANDARD
            .decode(&r.epk)
            .ok()
            .and_then(|b| b.try_into().ok())
            .ok_or(SealError::Unopenable)?;
        let shared = key.0.diffie_hellman(&XPublic::from(epk));
        if !shared.was_contributory() {
            return Err(SealError::Unopenable);
        }
        let wrap = wrap_key(shared.as_bytes(), &epk, key.public().as_bytes());
        let wrapped = STANDARD
            .decode(&r.wrapped)
            .map_err(|_| SealError::Unopenable)?;
        let content = aead(&wrap)
            .decrypt(
                &Nonce::default(),
                Payload {
                    msg: &wrapped,
                    aad: &aad,
                },
            )
            .map_err(|_| SealError::Unopenable)?;
        let content: [u8; 32] = content.try_into().map_err(|_| SealError::Unopenable)?;
        let body = STANDARD
            .decode(&self.body)
            .map_err(|_| SealError::Unopenable)?;
        aead(&content)
            .decrypt(
                &Nonce::default(),
                Payload {
                    msg: &body,
                    aad: &aad,
                },
            )
            .map_err(|_| SealError::Unopenable)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// Seals `secret` for `connection` of `team` at `version` to every key in
/// `to`. `fill` writes random bytes: the content key and one ephemeral key
/// per recipient.
pub fn seal(
    team: &str,
    connection: &str,
    version: u64,
    to: &[PublicKey],
    secret: &[u8],
    fill: &mut dyn FnMut(&mut [u8]),
) -> Result<Envelope, SealError> {
    if secret.is_empty()
        || secret.len() > MAX_SECRET_BYTES
        || secret.iter().all(u8::is_ascii_whitespace)
    {
        return Err(SealError::BadSecret);
    }
    let ids: BTreeSet<String> = to.iter().map(PublicKey::id).collect();
    if to.is_empty() || to.len() > MAX_RECIPIENTS || ids.len() != to.len() {
        return Err(SealError::BadRecipients);
    }
    if team.is_empty() || connection.is_empty() || version == 0 {
        return Err(SealError::BadEnvelope("no team, connection or version"));
    }
    let aad = header(
        team,
        connection,
        version,
        ids.iter().map(String::as_str).collect(),
    );
    let mut content = [0u8; 32];
    fill(&mut content);
    let body = aead(&content)
        .encrypt(
            &Nonce::default(),
            Payload {
                msg: secret,
                aad: &aad,
            },
        )
        .map_err(|_| SealError::BadSecret)?;
    let mut recipients = Vec::with_capacity(to.len());
    for r in to {
        let mut e = [0u8; 32];
        fill(&mut e);
        let eph = StaticSecret::from(e);
        let epk = XPublic::from(&eph).to_bytes();
        let shared = eph.diffie_hellman(&XPublic::from(r.0));
        if !shared.was_contributory() {
            return Err(SealError::BadKey);
        }
        let wrap = wrap_key(shared.as_bytes(), &epk, &r.0);
        let wrapped = aead(&wrap)
            .encrypt(
                &Nonce::default(),
                Payload {
                    msg: &content,
                    aad: &aad,
                },
            )
            .map_err(|_| SealError::BadKey)?;
        recipients.push(Recipient {
            key: r.id(),
            epk: STANDARD.encode(epk),
            wrapped: STANDARD.encode(wrapped),
        });
    }
    content.fill(0);
    recipients.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(Envelope {
        v: SEALED_V1,
        team: team.to_owned(),
        connection: connection.to_owned(),
        version,
        recipients,
        body: STANDARD.encode(body),
    })
}

/// A fingerprint as 32 lowercase hex digits, spaces dropped, or none when
/// `text` is not one.
pub fn normalize_fingerprint(text: &str) -> Option<String> {
    let hex: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    (hex.len() == 32 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hex)
}

/// What shows that whoever re-sealed `envelope` holds a private key: a MAC
/// of the envelope under the exchange of `mine` with `theirs`. The worker
/// makes it with its own key and the tracker's challenge; the tracker makes
/// the same with the challenge's private half and the worker's public key.
pub fn reseal_proof(mine: &SecretKey, theirs: &PublicKey, envelope: &Envelope) -> Option<String> {
    let shared = mine.0.diffie_hellman(&XPublic::from(theirs.0));
    if !shared.was_contributory() {
        return None;
    }
    let digest = Sha256::digest(envelope.to_json().as_bytes());
    let mut out = [0u8; 32];
    Hkdf::<Sha256>::new(Some(&digest), shared.as_bytes())
        .expand(RESEAL_INFO, &mut out)
        .ok()?;
    Some(STANDARD.encode(out))
}

/// The associated data of every seal in an envelope.
fn header(team: &str, connection: &str, version: u64, keys: BTreeSet<&str>) -> Vec<u8> {
    let mut h = format!("kbl sealed v1\0{team}\0{connection}\0{version}");
    for k in keys {
        h.push('\0');
        h.push_str(k);
    }
    h.into_bytes()
}

fn wrap_key(shared: &[u8; 32], epk: &[u8; 32], recipient: &[u8; 32]) -> [u8; 32] {
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(epk);
    salt[32..].copy_from_slice(recipient);
    let mut out = [0u8; 32];
    // 32 bytes is always a valid HKDF-SHA256 output length.
    let _ = Hkdf::<Sha256>::new(Some(&salt), shared).expand(WRAP_INFO, &mut out);
    out
}

fn aead(key: &[u8; 32]) -> ChaCha20Poly1305 {
    ChaCha20Poly1305::new(Key::from_slice(key))
}

fn decode_len(s: &str, n: usize) -> bool {
    STANDARD.decode(s).is_ok_and(|b| b.len() == n)
}

#[cfg(test)]
mod tests;
