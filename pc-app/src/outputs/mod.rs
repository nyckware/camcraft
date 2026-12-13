#[cfg(target_os = "linux")]
pub mod vcam_linux;
#[cfg(target_os = "linux")]
pub mod vmic_linux;

use anyhow::Result;

#[derive(Debug, Clone)]
pub struct VirtualDeviceInfo {
    pub path: String,
    pub name: String,
}

/// Abstracción multiplataforma para la cámara web virtual (Linux: v4l2loopback, futuro: Windows MF/DirectShow).
pub trait VirtualCamera: Send {
    fn device_path(&self) -> &str;
    fn configure(&mut self, width: usize, height: usize) -> Result<()>;
    fn write_yuyv_frame(&mut self, yuyv: &[u8]) -> Result<()>;
}

/// Abstracción multiplataforma para el micrófono virtual (Linux: PipeWire/PulseAudio, futuro: Windows WASAPI/VAC).
pub trait VirtualMic: Send {
    fn is_active(&self) -> bool;
    fn write_pcm_s16le_48k_mono(&mut self, pcm: &[u8]) -> Result<()>;
}
