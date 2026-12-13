use crate::i18n::Lang;
use crate::tr;
use anyhow::{bail, Context, Result};
use std::path::PathBuf;
use tokio::process::Command;

pub const ANDROID_AUTO_START_ACTION: &str = "com.camcraft.action.AUTO_START";
pub const ANDROID_MAIN_COMPONENT: &str = "com.camcraft/.MainActivity";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbDevice {
    pub serial: String,
    pub state: String,
    pub model: String,
}

fn resolve_adb_binary() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let local_adb = dir.join("adb.exe");
                if local_adb.is_file() {
                    return local_adb;
                }
            }
        }
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let sdk_adb = PathBuf::from(local_app_data)
                .join("Android")
                .join("Sdk")
                .join("platform-tools")
                .join("adb.exe");
            if sdk_adb.is_file() {
                return sdk_adb;
            }
        }
        return PathBuf::from("adb.exe");
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(home) = std::env::var("HOME") {
            let sdk_adb = PathBuf::from(home).join("Android/Sdk/platform-tools/adb");
            if sdk_adb.is_file() {
                return sdk_adb;
            }
        }
        PathBuf::from("adb")
    }
}

/// Lista los teléfonos Android detectados por `adb devices -l`.
pub async fn list_adb_devices(lang: Lang) -> Result<Vec<AdbDevice>> {
    let output = Command::new(resolve_adb_binary())
        .args(["devices", "-l"])
        .output()
        .await
        .context(lang.pick(
            "No se pudo ejecutar 'adb'. Verifica que android-tools o Android SDK esté instalado.",
            "Could not run 'adb'. Make sure android-tools or the Android SDK is installed.",
        ))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(tr!(
            lang,
            "'adb devices' devolvió error: {}",
            "'adb devices' returned an error: {}",
            stderr.trim()
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut devices = Vec::new();

    for line in stdout.lines().skip(1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('*') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(serial) = parts.next() else {
            continue;
        };
        let Some(state) = parts.next() else {
            continue;
        };
        let mut model = "Android".to_string();
        for token in parts {
            if let Some(m) = token.strip_prefix("model:") {
                model = m.replace('_', " ");
            }
        }
        devices.push(AdbDevice {
            serial: serial.to_string(),
            state: state.to_string(),
            model,
        });
    }

    Ok(devices)
}

/// Despierta el teléfono (si tiene la pantalla apagada) e inicia automáticamente CamCraft
/// y su servidor de streaming mediante `adb shell am start`.
pub async fn launch_android_app(serial: Option<&str>, lang: Lang) -> Result<()> {
    let adb_bin = resolve_adb_binary();

    let mut wake_cmd = Command::new(&adb_bin);
    if let Some(s) = serial {
        wake_cmd.args(["-s", s]);
    }
    let _ = wake_cmd
        .args(["shell", "input", "keyevent", "KEYCODE_WAKEUP"])
        .output()
        .await;

    let mut start_cmd = Command::new(&adb_bin);
    if let Some(s) = serial {
        start_cmd.args(["-s", s]);
    }
    let output = start_cmd
        .args([
            "shell",
            "am",
            "start",
            "-W",
            "-n",
            ANDROID_MAIN_COMPONENT,
            "-a",
            ANDROID_AUTO_START_ACTION,
            "--ez",
            "auto_start",
            "true",
        ])
        .output()
        .await
        .context(lang.pick(
            "Fallo al ejecutar 'adb shell am start'",
            "Failed to run 'adb shell am start'",
        ))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    if !output.status.success() || stdout.contains("Error:") || stderr.contains("Error:") {
        if stdout.contains("does not exist") || stderr.contains("does not exist") {
            bail!(lang.pick(
                "La app CamCraft no parece estar instalada en el teléfono.",
                "The CamCraft app does not seem to be installed on the phone."
            ));
        }
        bail!(tr!(
            lang,
            "No se pudo iniciar la app en el teléfono: {} {}",
            "Could not start the app on the phone: {} {}",
            stdout.trim(),
            stderr.trim()
        ));
    }

    Ok(())
}

/// Configura `adb [-s SERIAL] forward tcp:PORT tcp:PORT` para tunelizar CamCraft por cable USB.
pub async fn setup_usb_forward(serial: Option<&str>, port: u16, lang: Lang) -> Result<()> {
    let mut cmd = Command::new(resolve_adb_binary());
    if let Some(s) = serial {
        cmd.args(["-s", s]);
    }
    let tcp_spec = format!("tcp:{port}");
    let output = cmd
        .args(["forward", &tcp_spec, &tcp_spec])
        .output()
        .await
        .context(lang.pick(
            "Fallo al ejecutar 'adb forward'",
            "Failed to run 'adb forward'",
        ))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(tr!(
            lang,
            "Error en adb forward: {}",
            "adb forward error: {}",
            stderr.trim()
        ));
    }
    Ok(())
}
