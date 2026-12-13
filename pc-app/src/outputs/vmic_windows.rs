use crate::outputs::VirtualMic;
use anyhow::{bail, Result};

/// Comprueba o prepara el micrófono virtual en Windows.
/// (Reservado para integración WASAPI / Virtual Audio Cable en Windows.)
pub fn ensure_camcraft_virtual_mic() -> Result<bool> {
    Ok(false)
}

pub fn try_start_virtual_mic() -> Result<Box<dyn VirtualMic>> {
    bail!("Micrófono virtual en Windows aún no disponible.")
}
