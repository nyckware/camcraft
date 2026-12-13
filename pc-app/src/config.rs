use crate::i18n::Lang;
use crate::protocol::{StreamSettings, DEFAULT_PORT};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::PathBuf;

/// Configuración de la app de PC que se conserva entre ejecuciones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// `None` = todavía no se eligió idioma; se usa el del sistema.
    pub language: Option<Lang>,
    pub settings: StreamSettings,
    pub use_wifi: bool,
    pub wifi_host: String,
    pub port: u16,
    pub pairing_pin: String,
    pub auto_launch_usb: bool,
    pub local_audio_gain: f32,
    pub local_audio_muted: bool,
    pub check_updates_on_startup: bool,
    pub auto_reconnect: bool,
    pub show_event_log: bool,
    pub ui_scale: f32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            language: None,
            settings: StreamSettings::default(),
            use_wifi: false,
            wifi_host: "192.168.1.50".to_string(),
            port: DEFAULT_PORT,
            pairing_pin: String::new(),
            auto_launch_usb: true,
            local_audio_gain: 1.0,
            local_audio_muted: false,
            check_updates_on_startup: true,
            auto_reconnect: true,
            show_event_log: false,
            ui_scale: 1.0,
        }
    }
}

impl AppConfig {
    pub fn lang(&self) -> Lang {
        self.language.unwrap_or_else(Lang::detect_system)
    }

    /// Corrige valores fuera de rango (archivo editado a mano o de una versión anterior).
    fn sanitize(&mut self) {
        let s = &mut self.settings;
        if s.camera_id.trim().is_empty() {
            s.camera_id = "0".to_string();
        }
        s.width = s.width.clamp(160, 7680);
        s.height = s.height.clamp(120, 4320);
        s.fps = s.fps.clamp(1, 120);
        s.bitrate_kbps = s.bitrate_kbps.clamp(500, 50_000);
        if !s.zoom.is_finite() {
            s.zoom = 1.0;
        }
        s.zoom = s.zoom.clamp(1.0, 20.0);
        s.exposure_ev = s.exposure_ev.clamp(-4, 4);
        if !matches!(s.rotation_deg, 0 | 90 | 180 | 270) {
            s.rotation_deg = 0;
        }
        if !matches!(
            s.white_balance.as_str(),
            "auto" | "daylight" | "cloudy" | "incandescent" | "fluorescent"
        ) {
            s.white_balance = "auto".to_string();
        }

        self.port = self.port.max(1024);
        self.wifi_host = self.wifi_host.trim().to_string();
        self.pairing_pin = self.pairing_pin.trim().to_string();
        if !self.local_audio_gain.is_finite() {
            self.local_audio_gain = 1.0;
        }
        self.local_audio_gain = self.local_audio_gain.clamp(0.0, 3.0);
        if !self.ui_scale.is_finite() {
            self.ui_scale = 1.0;
        }
        self.ui_scale = self.ui_scale.clamp(0.75, 1.75);
    }
}

/// Ruta persistente de configuración:
/// - Linux: `$XDG_CONFIG_HOME/camcraft/settings.json` (o `~/.config/camcraft/settings.json`).
/// - Windows: `%APPDATA%\CamCraft\settings.json`.
pub fn config_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .map(|h| PathBuf::from(h).join("AppData").join("Roaming"))
            })?;
        Some(base.join("CamCraft").join("settings.json"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("camcraft").join("settings.json"))
    }
}

/// Lee la configuración guardada; si no existe o está dañada, devuelve la de fábrica.
pub fn load_or_default() -> AppConfig {
    let loaded = config_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<AppConfig>(&text).ok());

    match loaded {
        Some(mut cfg) => {
            cfg.sanitize();
            cfg.settings.black_screen = false;
            cfg
        }
        None => AppConfig::default(),
    }
}

/// Guarda de forma atómica (archivo temporal + renombrado).
pub fn save(cfg: &AppConfig) -> io::Result<()> {
    let path = config_path().ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "no se pudo determinar la carpeta de configuración")
    })?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_and_defaults_for_missing_fields() {
        let mut cfg = AppConfig::default();
        cfg.language = Some(Lang::En);
        cfg.settings.zoom = 2.5;
        let json = serde_json::to_string(&cfg).unwrap();
        let back: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, back);

        // Un archivo antiguo con campos faltantes debe completarse con valores por defecto
        let partial: AppConfig = serde_json::from_str(r#"{"port": 9000}"#).unwrap();
        assert_eq!(partial.port, 9000);
        assert_eq!(partial.settings, StreamSettings::default());
    }

    #[test]
    fn sanitize_fixes_out_of_range_values() {
        let mut cfg = AppConfig::default();
        cfg.settings.fps = 0;
        cfg.settings.rotation_deg = 45;
        cfg.settings.zoom = f32::NAN;
        cfg.port = 80;
        cfg.sanitize();
        assert_eq!(cfg.settings.fps, 1);
        assert_eq!(cfg.settings.rotation_deg, 0);
        assert_eq!(cfg.settings.zoom, 1.0);
        assert_eq!(cfg.port, 1024);
    }
}
