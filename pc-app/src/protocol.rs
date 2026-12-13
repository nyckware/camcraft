use crate::crypto::{CipherChannel, AES_GCM_TAG_LEN};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const PROTOCOL_MAGIC: [u8; 4] = *b"CCRF";
pub const PROTOCOL_VERSION: u8 = 1;
pub const HEADER_LEN: usize = 20;
pub const MAX_PAYLOAD_LEN: usize = 16 * 1024 * 1024; // 16 MiB límite de seguridad
pub const DEFAULT_PORT: u16 = 7878;

pub const FLAG_KEYFRAME: u8 = 0x01;
pub const FLAG_CODEC_CONFIG: u8 = 0x02;
pub const FLAG_AUDIO_OPUS: u8 = 0x04;
pub const FLAG_ENCRYPTED: u8 = 0x80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PacketType {
    VideoH264 = 1,
    AudioFrame = 2,
    ControlJson = 3,
    Ping = 4,
    Pong = 5,
    AuthServerHello = 6,
    AuthClientHello = 7,
    AuthResult = 8,
}

impl PacketType {
    pub fn from_u8(v: u8) -> Result<Self> {
        match v {
            1 => Ok(Self::VideoH264),
            2 => Ok(Self::AudioFrame),
            3 => Ok(Self::ControlJson),
            4 => Ok(Self::Ping),
            5 => Ok(Self::Pong),
            6 => Ok(Self::AuthServerHello),
            7 => Ok(Self::AuthClientHello),
            8 => Ok(Self::AuthResult),
            other => bail!("Tipo de paquete CCRF desconocido: 0x{other:02X}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PacketHeader {
    pub packet_type: PacketType,
    pub flags: u8,
    pub timestamp_us: u64,
    pub payload_len: u32,
}

impl PacketHeader {
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut buf = [0u8; HEADER_LEN];
        buf[0..4].copy_from_slice(&PROTOCOL_MAGIC);
        buf[4] = PROTOCOL_VERSION;
        buf[5] = self.packet_type as u8;
        buf[6] = self.flags;
        buf[7] = 0;
        buf[8..16].copy_from_slice(&self.timestamp_us.to_be_bytes());
        buf[16..20].copy_from_slice(&self.payload_len.to_be_bytes());
        buf
    }

    pub fn decode(buf: &[u8; HEADER_LEN]) -> Result<Self> {
        if buf[0..4] != PROTOCOL_MAGIC {
            bail!("Magic inválido en paquete CCRF: {:?}", &buf[0..4]);
        }
        if buf[4] != PROTOCOL_VERSION {
            bail!(
                "Versión de protocolo no soportada: {} (esperada {})",
                buf[4],
                PROTOCOL_VERSION
            );
        }
        let packet_type = PacketType::from_u8(buf[5])?;
        let flags = buf[6];
        let timestamp_us = u64::from_be_bytes(buf[8..16].try_into().unwrap());
        let payload_len = u32::from_be_bytes(buf[16..20].try_into().unwrap());
        if (payload_len as usize) > MAX_PAYLOAD_LEN {
            bail!("Payload excede el límite máximo ({} bytes)", payload_len);
        }
        Ok(Self {
            packet_type,
            flags,
            timestamp_us,
            payload_len,
        })
    }
}

#[derive(Debug, Clone)]
pub struct Packet {
    pub header: PacketHeader,
    pub payload: Vec<u8>,
}

impl Packet {
    pub fn control(msg: &ControlMessage, timestamp_us: u64) -> Result<Self> {
        let payload = serde_json::to_vec(msg).context("Error serializando ControlMessage")?;
        Ok(Self {
            header: PacketHeader {
                packet_type: PacketType::ControlJson,
                flags: 0,
                timestamp_us,
                payload_len: payload.len() as u32,
            },
            payload,
        })
    }

    pub fn ping(timestamp_us: u64) -> Self {
        Self {
            header: PacketHeader {
                packet_type: PacketType::Ping,
                flags: 0,
                timestamp_us,
                payload_len: 0,
            },
            payload: Vec::new(),
        }
    }

    pub fn pong(timestamp_us: u64) -> Self {
        Self {
            header: PacketHeader {
                packet_type: PacketType::Pong,
                flags: 0,
                timestamp_us,
                payload_len: 0,
            },
            payload: Vec::new(),
        }
    }

    pub fn auth_client_hello(payload: Vec<u8>, timestamp_us: u64) -> Self {
        Self {
            header: PacketHeader {
                packet_type: PacketType::AuthClientHello,
                flags: 0,
                timestamp_us,
                payload_len: payload.len() as u32,
            },
            payload,
        }
    }

    pub async fn read_from<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Self> {
        let mut hdr_buf = [0u8; HEADER_LEN];
        reader
            .read_exact(&mut hdr_buf)
            .await
            .context("Conexión cerrada o error leyendo cabecera CCRF")?;
        let header = PacketHeader::decode(&hdr_buf)?;
        let mut payload = vec![0u8; header.payload_len as usize];
        if !payload.is_empty() {
            reader
                .read_exact(&mut payload)
                .await
                .context("Error leyendo payload CCRF")?;
        }
        Ok(Self { header, payload })
    }

    pub async fn read_encrypted<R: AsyncRead + Unpin>(
        reader: &mut R,
        rx_cipher: &mut CipherChannel,
    ) -> Result<Self> {
        let mut hdr_buf = [0u8; HEADER_LEN];
        reader
            .read_exact(&mut hdr_buf)
            .await
            .context("Conexión cerrada o error leyendo cabecera CCRF")?;
        let mut header = PacketHeader::decode(&hdr_buf)?;
        if (header.flags & FLAG_ENCRYPTED) == 0 {
            bail!("Se recibió un paquete sin cifrar en una sesión cifrada");
        }
        let mut ciphertext = vec![0u8; header.payload_len as usize];
        reader
            .read_exact(&mut ciphertext)
            .await
            .context("Error leyendo payload cifrado CCRF")?;
        let plaintext = rx_cipher.decrypt(&ciphertext, &hdr_buf)?;
        header.flags &= !FLAG_ENCRYPTED;
        header.payload_len = plaintext.len() as u32;
        Ok(Self {
            header,
            payload: plaintext,
        })
    }

    pub async fn write_to<W: AsyncWrite + Unpin>(&self, writer: &mut W) -> Result<()> {
        let hdr = self.header.encode();
        writer.write_all(&hdr).await?;
        if !self.payload.is_empty() {
            writer.write_all(&self.payload).await?;
        }
        writer.flush().await?;
        Ok(())
    }

    pub async fn write_encrypted<W: AsyncWrite + Unpin>(
        &self,
        writer: &mut W,
        tx_cipher: &mut CipherChannel,
    ) -> Result<()> {
        let wire_header = PacketHeader {
            packet_type: self.header.packet_type,
            flags: self.header.flags | FLAG_ENCRYPTED,
            timestamp_us: self.header.timestamp_us,
            payload_len: (self.payload.len() + AES_GCM_TAG_LEN) as u32,
        };
        let hdr_bytes = wire_header.encode();
        let ciphertext = tx_cipher.encrypt(&self.payload, &hdr_bytes)?;
        writer.write_all(&hdr_bytes).await?;
        writer.write_all(&ciphertext).await?;
        writer.flush().await?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraInfo {
    pub id: String,
    pub name: String,
    pub facing: String,
    pub max_zoom: f32,
    pub has_flash: bool,
    pub resolutions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct StreamSettings {
    pub camera_id: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub zoom: f32,
    pub torch: bool,
    pub auto_focus: bool,
    pub exposure_ev: i32,
    pub rotation_deg: u16,
    pub mirror_horizontal: bool,
    pub mirror_vertical: bool,
    pub audio_enabled: bool,
    pub white_balance: String,
    pub video_stabilization: bool,
    pub black_screen: bool,
}

impl Default for StreamSettings {
    fn default() -> Self {
        Self {
            camera_id: "0".to_string(),
            width: 1280,
            height: 720,
            fps: 30,
            bitrate_kbps: 4_000,
            zoom: 1.0,
            torch: false,
            auto_focus: true,
            exposure_ev: 0,
            rotation_deg: 0,
            mirror_horizontal: false,
            mirror_vertical: false,
            audio_enabled: true,
            white_balance: "auto".to_string(),
            video_stabilization: true,
            black_screen: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlMessage {
    DeviceHello {
        device_model: String,
        protocol_version: u8,
        cameras: Vec<CameraInfo>,
    },
    Telemetry {
        battery_percent: u8,
        charging: bool,
        device_temp_c: f32,
        actual_fps: f32,
        video_bitrate_kbps: u32,
    },
    ApplySettings {
        #[serde(flatten)]
        settings: StreamSettings,
    },
    TriggerAutofocus,
    RequestKeyframe,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_roundtrip() {
        let original = PacketHeader {
            packet_type: PacketType::VideoH264,
            flags: FLAG_KEYFRAME | FLAG_CODEC_CONFIG,
            timestamp_us: 123_456_789,
            payload_len: 4096,
        };
        let encoded = original.encode();
        let decoded = PacketHeader::decode(&encoded).expect("Debe decodificar cabecera válida");
        assert_eq!(original, decoded);
    }

    #[test]
    fn control_json_serialization() {
        let msg = ControlMessage::ApplySettings {
            settings: StreamSettings::default(),
        };
        let json = serde_json::to_string(&msg).unwrap();
        assert!(json.contains("\"type\":\"apply_settings\""));
        assert!(json.contains("\"width\":1280"));
    }
}
