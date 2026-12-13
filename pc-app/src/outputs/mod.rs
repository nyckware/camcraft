#[cfg(target_os = "linux")]
pub mod vcam_linux;
#[cfg(target_os = "linux")]
pub mod vmic_linux;

#[cfg(target_os = "windows")]
pub mod vcam_windows;
#[cfg(target_os = "windows")]
pub mod vmic_windows;

use crate::i18n::Lang;
use anyhow::Result;

#[derive(Debug, Clone)]
pub struct VirtualDeviceInfo {
    pub path: String,
    pub name: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DistroFamily {
    Fedora,
    DebianUbuntu,
    Arch,
    OpenSuse,
    Windows,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct DistroDetection {
    pub pretty_name: String,
    pub kernel_release: String,
    pub family: DistroFamily,
    pub install_script: Option<String>,
}

impl DistroDetection {
    pub fn packages_summary(&self, lang: Lang) -> &'static str {
        match self.family {
            DistroFamily::Fedora => lang.pick(
                "Repositorio RPM Fusion Free (si falta), akmod-v4l2loopback y kernel-devel (compilado con akmods)",
                "RPM Fusion Free repository (if missing), akmod-v4l2loopback, and kernel-devel (built with akmods)",
            ),
            DistroFamily::DebianUbuntu => lang.pick(
                "v4l2loopback-dkms y linux-headers para el kernel actual (vía apt-get)",
                "v4l2loopback-dkms and linux-headers for the running kernel (via apt-get)",
            ),
            DistroFamily::Arch => lang.pick(
                "v4l2loopback-dkms (vía pacman)",
                "v4l2loopback-dkms (via pacman)",
            ),
            DistroFamily::OpenSuse => lang.pick(
                "v4l2loopback-kmp-default (vía zypper)",
                "v4l2loopback-kmp-default (via zypper)",
            ),
            DistroFamily::Windows => lang.pick(
                "Driver de cámara virtual para Windows (próximamente)",
                "Windows virtual camera driver (coming soon)",
            ),
            DistroFamily::Unknown => lang.pick(
                "Distribución no reconocida automáticamente (instala v4l2loopback manualmente)",
                "Distribution not recognized automatically (install v4l2loopback manually)",
            ),
        }
    }
}

/// Abstracción multiplataforma para la cámara web virtual (Linux: v4l2loopback, Windows: MF/DirectShow).
pub trait VirtualCamera: Send {
    fn device_path(&self) -> &str;
    fn configure(&mut self, width: usize, height: usize) -> Result<()>;
    fn write_yuyv_frame(&mut self, yuyv: &[u8]) -> Result<()>;
}

/// Abstracción multiplataforma para el micrófono virtual (Linux: PipeWire/PulseAudio, Windows: WASAPI/VAC).
pub trait VirtualMic: Send {
    fn is_active(&self) -> bool;
    fn write_pcm_s16le_48k_mono(&mut self, pcm: &[u8]) -> Result<()>;
}

pub fn detect_platform_info() -> DistroDetection {
    #[cfg(target_os = "linux")]
    {
        vcam_linux::detect_linux_distro()
    }
    #[cfg(target_os = "windows")]
    {
        vcam_windows::detect_windows_info()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        DistroDetection {
            pretty_name: std::env::consts::OS.to_string(),
            kernel_release: std::env::consts::ARCH.to_string(),
            family: DistroFamily::Unknown,
            install_script: None,
        }
    }
}

pub fn discover_vcam_devices() -> Vec<VirtualDeviceInfo> {
    #[cfg(target_os = "linux")]
    {
        vcam_linux::discover_v4l2_devices()
    }
    #[cfg(target_os = "windows")]
    {
        vcam_windows::discover_vcam_devices()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        Vec::new()
    }
}

pub fn has_camcraft_vcam(devices: &[VirtualDeviceInfo]) -> bool {
    #[cfg(target_os = "linux")]
    {
        vcam_linux::has_camcraft_v4l2_device(devices)
    }
    #[cfg(target_os = "windows")]
    {
        vcam_windows::has_camcraft_vcam(devices)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = devices;
        false
    }
}

pub async fn is_vcam_module_installed() -> bool {
    #[cfg(target_os = "linux")]
    {
        vcam_linux::is_v4l2loopback_module_installed().await
    }
    #[cfg(target_os = "windows")]
    {
        vcam_windows::is_vcam_module_installed().await
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        false
    }
}

pub fn is_permanent_vcam_installed() -> bool {
    #[cfg(target_os = "linux")]
    {
        vcam_linux::is_permanent_vcam_installed()
    }
    #[cfg(target_os = "windows")]
    {
        vcam_windows::is_permanent_vcam_installed()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        false
    }
}

pub fn should_prompt_vcam_setup() -> bool {
    cfg!(target_os = "linux")
}

pub fn open_virtual_camera(path: &str) -> Result<Box<dyn VirtualCamera>> {
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(vcam_linux::LinuxV4l2Camera::open(path)?))
    }
    #[cfg(target_os = "windows")]
    {
        vcam_windows::open_virtual_camera(path)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = path;
        anyhow::bail!("Virtual camera unsupported on this platform")
    }
}

pub async fn setup_or_install_vcam<F>(
    install_missing_package: bool,
    permanent: bool,
    distro: &DistroDetection,
    lang: Lang,
    on_progress: F,
) -> Result<()>
where
    F: FnMut(String),
{
    #[cfg(target_os = "linux")]
    {
        vcam_linux::setup_or_install_vcam(
            install_missing_package,
            permanent,
            distro,
            lang,
            on_progress,
        )
        .await
    }
    #[cfg(target_os = "windows")]
    {
        vcam_windows::setup_or_install_vcam(
            install_missing_package,
            permanent,
            distro,
            lang,
            on_progress,
        )
        .await
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (install_missing_package, permanent, distro, lang, on_progress);
        anyhow::bail!("Unsupported platform")
    }
}

pub fn ensure_virtual_mic() -> Result<bool> {
    #[cfg(target_os = "linux")]
    {
        vmic_linux::ensure_camcraft_virtual_mic()
    }
    #[cfg(target_os = "windows")]
    {
        vmic_windows::ensure_camcraft_virtual_mic()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        Ok(false)
    }
}

pub fn try_start_virtual_mic() -> Result<Box<dyn VirtualMic>> {
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(vmic_linux::LinuxPulseVirtualMic::try_start()?))
    }
    #[cfg(target_os = "windows")]
    {
        vmic_windows::try_start_virtual_mic()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        anyhow::bail!("Virtual mic unsupported on this platform")
    }
}
