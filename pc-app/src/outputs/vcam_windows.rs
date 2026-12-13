use crate::i18n::Lang;
use crate::outputs::{DistroDetection, DistroFamily, VirtualCamera, VirtualDeviceInfo};
use anyhow::{bail, Result};

/// Información de plataforma Windows para la interfaz de salidas virtuales.
pub fn detect_windows_info() -> DistroDetection {
    DistroDetection {
        pretty_name: "Windows".to_string(),
        kernel_release: std::env::consts::ARCH.to_string(),
        family: DistroFamily::Windows,
        install_script: None,
    }
}

/// Descubre dispositivos de cámara virtual disponibles en Windows.
/// (Reservado para integración con driver DirectShow / Media Foundation en Windows.)
pub fn discover_vcam_devices() -> Vec<VirtualDeviceInfo> {
    Vec::new()
}

pub fn has_camcraft_vcam(_devices: &[VirtualDeviceInfo]) -> bool {
    false
}

pub async fn is_vcam_module_installed() -> bool {
    false
}

pub fn is_permanent_vcam_installed() -> bool {
    false
}

pub fn open_virtual_camera(_path: &str) -> Result<Box<dyn VirtualCamera>> {
    bail!("La salida de cámara virtual en Windows estará disponible próximamente.")
}

pub async fn setup_or_install_vcam<F>(
    _install_missing_package: bool,
    _permanent: bool,
    _distro: &DistroDetection,
    lang: Lang,
    _on_progress: F,
) -> Result<()>
where
    F: FnMut(String),
{
    bail!(lang.pick(
        "El driver de cámara virtual para Windows aún no está integrado en esta versión.",
        "The Windows virtual camera driver is not integrated yet in this version.",
    ))
}
