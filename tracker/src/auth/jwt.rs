//! Compact JWS: the tracker's own ES256 tokens, and checking an IdP's ID
//! token against its JWKS. Only ES256 and RS256, the two the Felix control
//! plane accepts too; `none` and HMAC are never taken.

use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD as B64};
use ring::rand::SystemRandom;
use ring::signature::{
    ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair,
    RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents, UnparsedPublicKey,
};
use ring::{aead, hkdf};
use serde_json::{Map, Value, json};

/// The longest token read, so a huge header cannot cost much to decode.
pub(crate) const MAX_TOKEN_BYTES: usize = 16 * 1024;

/// One P-256 key and its JWK.
struct Signer {
    pair: EcdsaKeyPair,
    kid: String,
    x: String,
    y: String,
    /// Key material for secrets derived from this key (the login cookie's).
    prk: hkdf::Prk,
}

impl Signer {
    fn from_pem(pem: &str) -> Result<Self> {
        let der = pem_der(pem)?;
        let rng = SystemRandom::new();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &der, &rng)
            .map_err(|_| anyhow::anyhow!("not a PKCS#8 P-256 private key"))?;
        let public = pair.public_key().as_ref();
        anyhow::ensure!(
            public.len() == 65 && public[0] == 4,
            "unexpected public key form"
        );
        let x = B64.encode(&public[1..33]);
        let y = B64.encode(&public[33..]);
        // RFC 7638: the required members in order, no spaces.
        let thumb = format!(r#"{{"crv":"P-256","kty":"EC","x":"{x}","y":"{y}"}}"#);
        let kid = B64.encode(ring::digest::digest(
            &ring::digest::SHA256,
            thumb.as_bytes(),
        ));
        let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, b"kbl-tracker").extract(&der);
        Ok(Self {
            pair,
            kid,
            x,
            y,
            prk,
        })
    }

    fn jwk(&self) -> Value {
        json!({
            "kty": "EC", "crv": "P-256", "x": self.x, "y": self.y,
            "kid": self.kid, "alg": "ES256", "use": "sig",
        })
    }

    fn verifies(&self, message: &[u8], signature: &[u8]) -> bool {
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, self.pair.public_key().as_ref())
            .verify(message, signature)
            .is_ok()
    }
}

/// The key that signs, and the keys it replaced, which still verify and stay
/// in the JWKS until the tokens they signed have expired everywhere.
pub(crate) struct Keys {
    current: Signer,
    previous: Vec<Signer>,
    rng: SystemRandom,
}

impl Keys {
    pub(crate) fn from_pems(current: &str, previous: &[String]) -> Result<Self> {
        let current = Signer::from_pem(current).context("the signing key")?;
        let previous = previous
            .iter()
            .map(|p| Signer::from_pem(p).context("a previous signing key"))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            current,
            previous,
            rng: SystemRandom::new(),
        })
    }

    /// A new P-256 key as a PKCS#8 PEM.
    pub(crate) fn generate_pem() -> Result<String> {
        let rng = SystemRandom::new();
        let der = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
            .map_err(|_| anyhow::anyhow!("generate a signing key"))?;
        let body = STANDARD.encode(der.as_ref());
        let mut pem = String::from("-----BEGIN PRIVATE KEY-----\n");
        for line in body.as_bytes().chunks(64) {
            pem.push_str(std::str::from_utf8(line).expect("base64 is ascii"));
            pem.push('\n');
        }
        pem.push_str("-----END PRIVATE KEY-----\n");
        Ok(pem)
    }

    pub(crate) fn jwks(&self) -> Value {
        let keys: Vec<Value> = std::iter::once(&self.current)
            .chain(&self.previous)
            .map(Signer::jwk)
            .collect();
        json!({ "keys": keys })
    }

    /// `claims` signed with the current key.
    pub(crate) fn sign(&self, claims: &Value) -> String {
        let header = json!({ "alg": "ES256", "typ": "JWT", "kid": self.current.kid });
        let input = format!(
            "{}.{}",
            B64.encode(header.to_string()),
            B64.encode(claims.to_string())
        );
        let signature = self
            .current
            .pair
            .sign(&self.rng, input.as_bytes())
            .expect("ECDSA signing does not fail");
        format!("{input}.{}", B64.encode(signature.as_ref()))
    }

    /// An AES-256-GCM key per signing key, current first, derived for the use
    /// `info` names. Rotating the signing key rotates these with it.
    pub(crate) fn derived(&self, info: &[u8]) -> Vec<aead::LessSafeKey> {
        let info = [info];
        std::iter::once(&self.current)
            .chain(&self.previous)
            .map(|s| {
                let okm = s
                    .prk
                    .expand(&info, &aead::AES_256_GCM)
                    .expect("32 bytes is a valid HKDF length");
                aead::LessSafeKey::new(aead::UnboundKey::from(okm))
            })
            .collect()
    }

    /// The claims of a token one of these keys signed, unchecked otherwise.
    pub(crate) fn verify(&self, token: &str) -> Option<Map<String, Value>> {
        let parts = Parts::of(token)?;
        if parts.alg() != Some("ES256") {
            return None;
        }
        let signer = std::iter::once(&self.current)
            .chain(&self.previous)
            .find(|s| Some(s.kid.as_str()) == parts.kid())?;
        signer
            .verifies(parts.input.as_bytes(), &parts.signature)
            .then_some(parts.claims)
    }
}

/// A token split and decoded, its signature not checked yet.
pub(crate) struct Parts<'a> {
    header: Map<String, Value>,
    pub(crate) claims: Map<String, Value>,
    input: &'a str,
    signature: Vec<u8>,
}

impl<'a> Parts<'a> {
    pub(crate) fn of(token: &'a str) -> Option<Self> {
        if token.len() > MAX_TOKEN_BYTES {
            return None;
        }
        let (input, signature) = token.rsplit_once('.')?;
        let (header, claims) = input.split_once('.')?;
        if claims.contains('.') {
            return None;
        }
        let object = |part: &str| -> Option<Map<String, Value>> {
            match serde_json::from_slice(&B64.decode(part).ok()?).ok()? {
                Value::Object(map) => Some(map),
                _ => None,
            }
        };
        Some(Self {
            header: object(header)?,
            claims: object(claims)?,
            input,
            signature: B64.decode(signature).ok()?,
        })
    }

    fn alg(&self) -> Option<&str> {
        self.header.get("alg").and_then(Value::as_str)
    }

    pub(crate) fn kid(&self) -> Option<&str> {
        self.header.get("kid").and_then(Value::as_str)
    }

    /// Whether a key of `jwks` signed it. The key is the one its `kid` names,
    /// or the only key of the right type when the token names none.
    pub(crate) fn signed_by(&self, jwks: &Value) -> bool {
        let Some(alg) = self.alg() else {
            return false;
        };
        let kty = match alg {
            "ES256" => "EC",
            "RS256" => "RSA",
            _ => return false,
        };
        let keys: Vec<&Value> = jwks
            .get("keys")
            .and_then(Value::as_array)
            .map(|k| {
                k.iter()
                    .filter(|k| k.get("kty").and_then(Value::as_str) == Some(kty))
                    .filter(|k| {
                        k.get("use")
                            .and_then(Value::as_str)
                            .is_none_or(|u| u == "sig")
                    })
                    .filter(|k| {
                        k.get("alg")
                            .and_then(Value::as_str)
                            .is_none_or(|a| a == alg)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let key = match self.kid() {
            Some(kid) => keys
                .into_iter()
                .find(|k| k.get("kid").and_then(Value::as_str) == Some(kid)),
            None if keys.len() == 1 => keys.into_iter().next(),
            None => None,
        };
        let Some(key) = key else {
            return false;
        };
        let field = |name: &str| -> Option<Vec<u8>> {
            B64.decode(key.get(name)?.as_str()?.trim_end_matches('='))
                .ok()
        };
        let message = self.input.as_bytes();
        if alg == "ES256" {
            if key.get("crv").and_then(Value::as_str) != Some("P-256") {
                return false;
            }
            let (Some(x), Some(y)) = (field("x"), field("y")) else {
                return false;
            };
            if x.len() != 32 || y.len() != 32 {
                return false;
            }
            let mut point = vec![4u8];
            point.extend_from_slice(&x);
            point.extend_from_slice(&y);
            return UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, point)
                .verify(message, &self.signature)
                .is_ok();
        }
        let (Some(n), Some(e)) = (field("n"), field("e")) else {
            return false;
        };
        RsaPublicKeyComponents { n, e }
            .verify(&RSA_PKCS1_2048_8192_SHA256, message, &self.signature)
            .is_ok()
    }
}

/// The DER inside a PKCS#8 `PRIVATE KEY` PEM.
fn pem_der(pem: &str) -> Result<Vec<u8>> {
    let begin = "-----BEGIN PRIVATE KEY-----";
    let end = "-----END PRIVATE KEY-----";
    let start = pem
        .find(begin)
        .context("not a PKCS#8 PEM (-----BEGIN PRIVATE KEY-----)")?
        + begin.len();
    let stop = pem[start..].find(end).context("the PEM has no end line")? + start;
    let body: String = pem[start..stop]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    STANDARD.decode(body).context("the PEM is not base64")
}

/// Base64url without padding, as JWTs and PKCE use it.
pub(crate) fn b64(bytes: &[u8]) -> String {
    B64.encode(bytes)
}
