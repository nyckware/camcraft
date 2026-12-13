mod app;
mod config;
mod i18n;
mod media;
mod outputs;
mod protocol;
mod state;
mod transport;
mod updater;

use crate::app::CamCraftApp;
use crate::state::{BackendEvent, PreviewFrame, UiCommand};
use tokio::sync::mpsc;

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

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
        .with_inner_size([1180.0, 740.0])
        .with_min_inner_size([880.0, 560.0])
        .with_title(window_title);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(icon);
    }

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "CamCraft",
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
