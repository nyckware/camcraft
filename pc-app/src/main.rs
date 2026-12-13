#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod crypto;
mod i18n;
mod media;
mod outputs;
mod protocol;
mod state;
mod transport;
mod updater;

use crate::app::CamCraftApp;
use crate::state::{BackendEvent, PreviewFrame, UiCommand};
#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use tokio::sync::mpsc;

pub const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

/// En Wayland (Fedora/GNOME/KDE), el compositor ignora `_NET_WM_ICON` y busca el icono
/// asociando `app_id = "camcraft"` con `camcraft.desktop` + `hicolor/.../camcraft.png`.
/// Si la app se ejecuta como binario suelto (sin instalar .rpm/.deb), registra el icono
/// en `~/.local/share/` para que aparezca de inmediato en la ventana y el dock.
#[cfg(target_os = "linux")]
fn ensure_linux_desktop_icon() {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return;
    };
    let icon_dir = home.join(".local/share/icons/hicolor/256x256/apps");
    let icon_path = icon_dir.join("camcraft.png");
    if !icon_path.exists() {
        if fs::create_dir_all(&icon_dir).is_ok() {
            let _ = fs::write(&icon_path, APP_ICON_PNG);
        }
    }

    let sys_desktop = PathBuf::from("/usr/share/applications/camcraft.desktop");
    let user_apps_dir = home.join(".local/share/applications");
    let user_desktop = user_apps_dir.join("camcraft.desktop");
    if !sys_desktop.exists() && !user_desktop.exists() {
        if let Ok(exe) = std::env::current_exe() {
            if fs::create_dir_all(&user_apps_dir).is_ok() {
                let desktop = format!(
                    "[Desktop Entry]\n\
                     Type=Application\n\
                     Name=CamCraft\n\
                     Exec={}\n\
                     Icon=camcraft\n\
                     StartupWMClass=camcraft\n\
                     Terminal=false\n\
                     Categories=AudioVideo;Video;\n",
                    exe.display()
                );
                let _ = fs::write(&user_desktop, desktop);
            }
        }
    }
}

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    #[cfg(target_os = "linux")]
    ensure_linux_desktop_icon();

    let initial_config = config::load_or_default();
    let initial_lang = initial_config.lang();
    let window_title = format!(
        "CamCraft v{} — {}",
        env!("CARGO_PKG_VERSION"),
        initial_lang.pick("Cámara y Micrófono Remoto", "Remote Camera & Microphone")
    );

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("No se pudo iniciar el runtime asíncrono de Tokio");

    let rt_handle = runtime.handle().clone();

    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<UiCommand>();
    let (evt_tx, evt_rx) = mpsc::unbounded_channel::<BackendEvent>();
    // Canal acotado de capacidad 2 para frames RGBA hacia la GPU sin acumular latencia
    let (frame_tx, frame_rx) = std::sync::mpsc::sync_channel::<PreviewFrame>(2);

    let mut viewport = egui::ViewportBuilder::default()
        .with_app_id("camcraft")
        .with_inner_size([1180.0, 740.0])
        .with_min_inner_size([880.0, 560.0])
        .with_title(window_title);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(APP_ICON_PNG) {
        viewport = viewport.with_icon(icon);
    }

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "camcraft",
        native_options,
        Box::new(move |cc| {
            let egui_ctx = cc.egui_ctx.clone();
            let backend_cfg = initial_config.clone();
            rt_handle.spawn(transport::run_backend_loop(
                backend_cfg,
                cmd_rx,
                evt_tx,
                frame_tx,
                egui_ctx,
            ));
            Ok(Box::new(CamCraftApp::new(
                cc,
                initial_config,
                cmd_tx,
                evt_rx,
                frame_rx,
            )))
        }),
    )
}
