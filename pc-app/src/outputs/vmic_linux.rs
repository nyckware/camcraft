use crate::outputs::VirtualMic;
use anyhow::{Context, Result};
use std::io::Write;
use std::process::{Child, ChildStdin, Command, Stdio};

const DEFAULT_SINK_NAME: &str = "camcraft_sink";
const DEFAULT_SOURCE_NAME: &str = "camcraft_mic";

/// Verifica si el bus de audio `camcraft_sink` y la fuente `camcraft_mic` existen en PipeWire/PulseAudio.
pub fn is_camcraft_virtual_mic_present() -> bool {
    let Ok(sinks) = Command::new("pactl").args(["list", "short", "sinks"]).output() else {
        return false;
    };
    let Ok(sources) = Command::new("pactl").args(["list", "short", "sources"]).output() else {
        return false;
    };
    if !sinks.status.success() || !sources.status.success() {
        return false;
    }
    String::from_utf8_lossy(&sinks.stdout).contains(DEFAULT_SINK_NAME)
        && String::from_utf8_lossy(&sources.stdout).contains(DEFAULT_SOURCE_NAME)
}

/// Crea automáticamente en espacio de usuario (sin root) el bus `camcraft_sink`
/// y el micrófono virtual `CamCraft Mic` si aún no existen.
pub fn ensure_camcraft_virtual_mic() -> Result<bool> {
    if is_camcraft_virtual_mic_present() {
        return Ok(true);
    }

    let Ok(sinks_out) = Command::new("pactl").args(["list", "short", "sinks"]).output() else {
        return Ok(false);
    };
    if !sinks_out.status.success() {
        return Ok(false);
    }
    let sinks_text = String::from_utf8_lossy(&sinks_out.stdout);

    if !sinks_text.contains(DEFAULT_SINK_NAME) {
        let status = Command::new("pactl")
            .args([
                "load-module",
                "module-null-sink",
                &format!("sink_name={DEFAULT_SINK_NAME}"),
                "sink_properties=device.description=CamCraft_Audio_Bus",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("Error ejecutando pactl module-null-sink")?;
        if !status.success() {
            return Ok(false);
        }
    }

    let sources_out = Command::new("pactl")
        .args(["list", "short", "sources"])
        .output()
        .context("Error listando fuentes pactl")?;
    let sources_text = String::from_utf8_lossy(&sources_out.stdout);

    if !sources_text.contains(DEFAULT_SOURCE_NAME) {
        let status = Command::new("pactl")
            .args([
                "load-module",
                "module-remap-source",
                &format!("master={DEFAULT_SINK_NAME}.monitor"),
                &format!("source_name={DEFAULT_SOURCE_NAME}"),
                "source_properties=device.description=CamCraft_Mic",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("Error ejecutando pactl module-remap-source")?;
        if !status.success() {
            return Ok(false);
        }
    }

    Ok(is_camcraft_virtual_mic_present())
}

/// Envía audio PCM `s16le` 48 kHz mono de baja latencia al bus `camcraft_sink` mediante `pacat`,
/// el cual queda expuesto como micrófono real `CamCraft Mic` para Zoom, Discord, OBS, etc.
pub struct LinuxPulseVirtualMic {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
}

impl LinuxPulseVirtualMic {
    pub fn try_start() -> Result<Self> {
        let ready = ensure_camcraft_virtual_mic().unwrap_or(false);
        if !ready {
            return Ok(Self {
                child: None,
                stdin: None,
            });
        }

        let mut child = Command::new("pacat")
            .args([
                "--playback",
                &format!("--device={DEFAULT_SINK_NAME}"),
                "--format=s16le",
                "--rate=48000",
                "--channels=1",
                "--latency-msec=20",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("No se pudo iniciar 'pacat' hacia camcraft_sink")?;

        let stdin = child.stdin.take();
        Ok(Self {
            child: Some(child),
            stdin,
        })
    }
}

impl VirtualMic for LinuxPulseVirtualMic {
    fn is_active(&self) -> bool {
        self.stdin.is_some()
    }

    fn write_pcm_s16le_48k_mono(&mut self, pcm: &[u8]) -> Result<()> {
        if let Some(stdin) = self.stdin.as_mut() {
            stdin.write_all(pcm)?;
        }
        Ok(())
    }
}

impl Drop for LinuxPulseVirtualMic {
    fn drop(&mut self) {
        self.stdin.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
