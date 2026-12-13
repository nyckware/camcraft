use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{anyhow, bail, Context, Result};
use hmac::{Hmac, Mac};
use p256::ecdh::EphemeralSecret;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::PublicKey;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

pub const PUBKEY_UNCOMPRESSED_LEN: usize = 65;
pub const HANDSHAKE_NONCE_LEN: usize = 16;
pub const PROOF_LEN: usize = 32;
pub const AES_GCM_TAG_LEN: usize = 16;

pub const DIR_SERVER_TO_CLIENT: [u8; 4] = *b"S2C\0";
pub const DIR_CLIENT_TO_SERVER: [u8; 4] = *b"C2S\0";

fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key)
        .expect("HMAC acepta cualquier longitud de clave");
    for p in parts {
        mac.update(p);
    }
    let bytes = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    out
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Canal cifrado direccional con AES-256-GCM y contador monótono de 64 bits (sin reutilización de nonces).
pub struct CipherChannel {
    cipher: Aes256Gcm,
    dir_prefix: [u8; 4],
    seq: u64,
}

impl CipherChannel {
    pub fn new(key: &[u8; 32], dir_prefix: [u8; 4]) -> Self {
        let cipher = Aes256Gcm::new_from_slice(key).expect("Clave AES-256 de 32 bytes");
        Self {
            cipher,
            dir_prefix,
            seq: 0,
        }
    }

    fn next_nonce(&mut self) -> [u8; 12] {
        let mut nonce = [0u8; 12];
        nonce[0..4].copy_from_slice(&self.dir_prefix);
        nonce[4..12].copy_from_slice(&self.seq.to_be_bytes());
        self.seq = self.seq.wrapping_add(1);
        nonce
    }

    pub fn encrypt(&mut self, plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        let nonce_bytes = self.next_nonce();
        let nonce = Nonce::from_slice(&nonce_bytes);
        self.cipher
            .encrypt(
                nonce,
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| anyhow!("Error cifrando paquete AES-256-GCM"))
    }

    pub fn decrypt(&mut self, ciphertext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        let nonce_bytes = self.next_nonce();
        let nonce = Nonce::from_slice(&nonce_bytes);
        self.cipher
            .decrypt(
                nonce,
                Payload {
                    msg: ciphertext,
                    aad,
                },
            )
            .map_err(|_| anyhow!("Fallo de autenticación/descifrado AES-256-GCM"))
    }
}

pub struct ClientHandshakeState {
    pub client_hello_payload: Vec<u8>,
    expected_server_proof: [u8; 32],
    key_c2s: [u8; 32],
    key_s2c: [u8; 32],
}

impl ClientHandshakeState {
    /// Procesa `AuthServerHello` (`S_pub[65] || server_nonce[16]`), ejecuta ECDH P-256 con el PIN
    /// y genera `AuthClientHello` (`C_pub[65] || client_nonce[16] || client_proof[32]`).
    pub fn from_server_hello(server_hello: &[u8], pin: &str) -> Result<Self> {
        if server_hello.len() != PUBKEY_UNCOMPRESSED_LEN + HANDSHAKE_NONCE_LEN {
            bail!(
                "AuthServerHello inválido (longitud {})",
                server_hello.len()
            );
        }

        let s_pub_bytes = &server_hello[0..PUBKEY_UNCOMPRESSED_LEN];
        let server_nonce = &server_hello[PUBKEY_UNCOMPRESSED_LEN..];

        let server_pub = PublicKey::from_sec1_bytes(s_pub_bytes)
            .context("Clave pública P-256 del teléfono inválida")?;

        let client_secret = EphemeralSecret::random(&mut OsRng);
        let client_pub = PublicKey::from(&client_secret);
        let c_pub_encoded = client_pub.to_encoded_point(false);
        let c_pub_bytes = c_pub_encoded.as_bytes();
        if c_pub_bytes.len() != PUBKEY_UNCOMPRESSED_LEN {
            bail!("Error codificando clave pública P-256 del cliente");
        }

        let mut client_nonce = [0u8; HANDSHAKE_NONCE_LEN];
        OsRng.fill_bytes(&mut client_nonce);

        let shared = client_secret.diffie_hellman(&server_pub);
        let shared_bytes = shared.raw_secret_bytes();

        let pin_clean = pin.trim().as_bytes();
        let master_key = hmac_sha256(
            shared_bytes.as_slice(),
            &[b"camcraft-v2", pin_clean, server_nonce, &client_nonce],
        );
        let key_s2c = hmac_sha256(&master_key, &[b"s2c-aes256"]);
        let key_c2s = hmac_sha256(&master_key, &[b"c2s-aes256"]);
        let client_proof = hmac_sha256(&master_key, &[b"client-auth", c_pub_bytes, s_pub_bytes]);
        let expected_server_proof =
            hmac_sha256(&master_key, &[b"server-auth", s_pub_bytes, c_pub_bytes]);

        let mut payload =
            Vec::with_capacity(PUBKEY_UNCOMPRESSED_LEN + HANDSHAKE_NONCE_LEN + PROOF_LEN);
        payload.extend_from_slice(c_pub_bytes);
        payload.extend_from_slice(&client_nonce);
        payload.extend_from_slice(&client_proof);

        Ok(Self {
            client_hello_payload: payload,
            expected_server_proof,
            key_c2s,
            key_s2c,
        })
    }

    /// Verifica `AuthResult` (`[0x01] || server_proof[32]`) y devuelve `(tx_c2s, rx_s2c)`.
    pub fn finish(self, auth_result: &[u8]) -> Result<(CipherChannel, CipherChannel)> {
        if auth_result.is_empty() || auth_result[0] != 1 {
            bail!("PIN incorrecto o conexión rechazada por el teléfono");
        }
        if auth_result.len() != 1 + PROOF_LEN {
            bail!("Respuesta AuthResult malformada");
        }
        let server_proof = &auth_result[1..];
        if !constant_time_eq(server_proof, &self.expected_server_proof) {
            bail!("Fallo verificando la autenticidad criptográfica del teléfono");
        }

        let tx = CipherChannel::new(&self.key_c2s, DIR_CLIENT_TO_SERVER);
        let rx = CipherChannel::new(&self.key_s2c, DIR_SERVER_TO_CLIENT);
        Ok((tx, rx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simulate_server(
        pin: &str,
        client_hello_fn: impl FnOnce(&[u8]) -> ClientHandshakeState,
    ) -> Result<((CipherChannel, CipherChannel), (CipherChannel, CipherChannel))> {
        let s_secret = EphemeralSecret::random(&mut OsRng);
        let s_pub = PublicKey::from(&s_secret);
        let s_pub_enc = s_pub.to_encoded_point(false);
        let s_pub_bytes = s_pub_enc.as_bytes();
        let mut s_nonce = [0u8; HANDSHAKE_NONCE_LEN];
        OsRng.fill_bytes(&mut s_nonce);

        let mut server_hello = Vec::new();
        server_hello.extend_from_slice(s_pub_bytes);
        server_hello.extend_from_slice(&s_nonce);

        let client_state = client_hello_fn(&server_hello);
        let ch = &client_state.client_hello_payload;
        let c_pub_bytes = &ch[0..PUBKEY_UNCOMPRESSED_LEN];
        let c_nonce = &ch[PUBKEY_UNCOMPRESSED_LEN..PUBKEY_UNCOMPRESSED_LEN + HANDSHAKE_NONCE_LEN];
        let c_proof = &ch[PUBKEY_UNCOMPRESSED_LEN + HANDSHAKE_NONCE_LEN..];

        let c_pub = PublicKey::from_sec1_bytes(c_pub_bytes)?;
        let shared = s_secret.diffie_hellman(&c_pub);
        let master = hmac_sha256(
            shared.raw_secret_bytes().as_slice(),
            &[b"camcraft-v2", pin.trim().as_bytes(), &s_nonce, c_nonce],
        );
        let expected_c_proof = hmac_sha256(&master, &[b"client-auth", c_pub_bytes, s_pub_bytes]);
        if !constant_time_eq(c_proof, &expected_c_proof) {
            return match client_state.finish(&[0u8]) {
                Err(e) => Err(e),
                Ok(_) => bail!("Debió rechazar PIN incorrecto"),
            };
        }

        let s_proof = hmac_sha256(&master, &[b"server-auth", s_pub_bytes, c_pub_bytes]);
        let mut auth_res = vec![1u8];
        auth_res.extend_from_slice(&s_proof);

        let client_channels = client_state.finish(&auth_res)?;
        let key_s2c = hmac_sha256(&master, &[b"s2c-aes256"]);
        let key_c2s = hmac_sha256(&master, &[b"c2s-aes256"]);
        let server_channels = (
            CipherChannel::new(&key_s2c, DIR_SERVER_TO_CLIENT),
            CipherChannel::new(&key_c2s, DIR_CLIENT_TO_SERVER),
        );
        Ok((client_channels, server_channels))
    }

    #[test]
    fn ecdh_pin_handshake_and_aes_gcm_roundtrip() {
        let ((mut c_tx, mut c_rx), (mut s_tx, mut s_rx)) =
            simulate_server("482915", |sh| {
                ClientHandshakeState::from_server_hello(sh, "482915").unwrap()
            })
            .expect("Handshake con PIN correcto debe pasar");

        let aad = b"CCRF_HEADER_20_BYTES";
        let ct = c_tx.encrypt(b"hello secure camera", aad).unwrap();
        let pt = s_rx.decrypt(&ct, aad).unwrap();
        assert_eq!(pt, b"hello secure camera");

        let ct2 = s_tx.encrypt(b"video frame payload", aad).unwrap();
        let pt2 = c_rx.decrypt(&ct2, aad).unwrap();
        assert_eq!(pt2, b"video frame payload");
    }

    #[test]
    fn wrong_pin_is_rejected() {
        let res = simulate_server("482915", |sh| {
            ClientHandshakeState::from_server_hello(sh, "000000").unwrap()
        });
        assert!(res.is_err());
    }
}
