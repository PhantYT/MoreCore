//! Login encryption: RSA key exchange and the session server hash.

use rsa::pkcs8::EncodePublicKey;
use rsa::{Pkcs1v15Encrypt, RsaPrivateKey, RsaPublicKey};
use sha1::{Digest, Sha1};

/// The server's RSA key pair (1024-bit, like vanilla), generated at startup.
pub struct ServerKey {
    private: RsaPrivateKey,
    public_der: Vec<u8>,
}

impl ServerKey {
    pub fn generate() -> Result<Self, rsa::Error> {
        let mut rng = rand::thread_rng();
        let private = RsaPrivateKey::new(&mut rng, 1024)?;
        let public_der = RsaPublicKey::from(&private)
            .to_public_key_der()
            .map_err(|_| rsa::Error::Internal)?
            .as_bytes()
            .to_vec();
        Ok(Self { private, public_der })
    }

    /// X.509 SubjectPublicKeyInfo DER, as sent in Encryption Request.
    pub fn public_der(&self) -> &[u8] {
        &self.public_der
    }

    /// PKCS#1 v1.5 decryption of client data; `None` on any failure.
    pub fn decrypt(&self, data: &[u8]) -> Option<Vec<u8>> {
        self.private.decrypt(Pkcs1v15Encrypt, data).ok()
    }

    /// Test helper: encrypts like a client would.
    pub fn encrypt_for_test(&self, data: &[u8]) -> Vec<u8> {
        RsaPublicKey::from(&self.private)
            .encrypt(&mut rand::thread_rng(), Pkcs1v15Encrypt, data)
            .unwrap_or_default()
    }
}

/// Minecraft's hex digest: SHA-1 read as a signed big-endian integer, in hex without leading zeros.
pub fn minecraft_hex_digest(data: &[&[u8]]) -> String {
    let mut h = Sha1::new();
    for d in data {
        h.update(d);
    }
    let mut bytes: [u8; 20] = h.finalize().into();
    let negative = bytes[0] & 0x80 != 0;
    if negative {
        // Two's complement negation.
        let mut carry = true;
        for b in bytes.iter_mut().rev() {
            *b = !*b;
            if carry {
                let (v, c) = b.overflowing_add(1);
                *b = v;
                carry = c;
            }
        }
    }
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let trimmed = hex.trim_start_matches('0');
    let trimmed = if trimmed.is_empty() { "0" } else { trimmed };
    if negative {
        format!("-{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

/// The `serverId` hash sent to the session server in online mode.
pub fn server_hash(server_id: &str, shared_secret: &[u8], public_der: &[u8]) -> String {
    minecraft_hex_digest(&[server_id.as_bytes(), shared_secret, public_der])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_digests() {
        assert_eq!(
            minecraft_hex_digest(&[b"Notch"]),
            "4ed1f46bbe04bc756bcb17c0c7ce3e4632f06a48"
        );
        assert_eq!(
            minecraft_hex_digest(&[b"jeb_"]),
            "-7c9d5b0044c130109a5d7b5fb5c317c02b4e28c1"
        );
        assert_eq!(
            minecraft_hex_digest(&[b"simon"]),
            "88e16a1019277b15d58faf0541e11910eb756f6"
        );
    }

    #[test]
    fn rsa_round_trip() {
        let key = ServerKey::generate().unwrap();
        assert!(key.public_der().len() > 150);
        let secret = [42u8; 16];
        let enc = key.encrypt_for_test(&secret);
        assert_eq!(key.decrypt(&enc).as_deref(), Some(&secret[..]));
        assert_eq!(key.decrypt(&[1, 2, 3]), None);
    }
}
