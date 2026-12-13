use crate::config::{self, AppConfig};
use crate::i18n::Lang;
use crate::outputs::{DistroDetection, VirtualDeviceInfo};
use crate::protocol::{CameraInfo, StreamSettings};
use crate::state::{
    BackendEvent, ConnectionMode, ConnectionState, PreviewFrame, TelemetrySnapshot, UiCommand,
    VcamSetupMode,
};
use crate::tr;
use crate::transport::adb::AdbDevice;
use crate::transport::mdns::WifiDevice;
use crate::updater::{self, AvailableUpdate, UpdateInstallKind, CURRENT_VERSION, GITHUB_REPO};
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const MAX_LOG_LINES: usize = 200;
const SAVE_DEBOUNCE: Duration = Duration::from_millis(350);

pub struct CamCraftApp {
    cmd_tx: mpsc::UnboundedSender<UiCommand>,
    evt_rx: mpsc::UnboundedReceiver<BackendEvent>,
    frame_rx: std::sync::mpsc::Receiver<PreviewFrame>,

    lang: Lang,
    explicit_lang: Option<Lang>,
    mode: ConnectionMode,
    wifi_host: String,
    port: u16,
    port_input: String,
    pairing_pin: String,
    auto_launch_usb: bool,
    auto_reconnect: bool,
    connection_state: ConnectionState,

    adb_devices: Vec<AdbDevice>,
    selected_adb_serial: Option<String>,
    wifi_devices: Vec<WifiDevice>,

    vcam_devices: Vec<VirtualDeviceInfo>,
    selected_vcam_path: Option<String>,
    camcraft_vcam_present: bool,
    vcam_module_installed: bool,
    permanent_vcam_installed: bool,
    detected_distro: Option<DistroDetection>,
    show_vcam_setup_modal: bool,
    vcam_setup_busy: bool,
    vcam_progress_line: Option<String>,
    vcam_setup_feedback: Option<(bool, String)>,
    vmic_ready: bool,

    available_cameras: Vec<CameraInfo>,
    settings: StreamSettings,
    local_audio_gain: f32,
    local_audio_muted: bool,
    check_updates_on_startup: bool,
    show_event_log: bool,
    ui_scale: f32,
    show_settings_modal: bool,
    test_pattern: bool,

    update_checking: bool,
    available_update: Option<AvailableUpdate>,
    show_update_modal: bool,
    update_installing: bool,
    update_progress: f32,
    update_status_text: Option<String>,
    update_installed_ready_restart: bool,
    update_error: Option<String>,

    dirty_since: Option<Instant>,

    telemetry: TelemetrySnapshot,
    logo_texture: Option<egui::TextureHandle>,
    preview_texture: Option<egui::TextureHandle>,
    preview_dims: Option<(usize, usize)>,
    logs: VecDeque<String>,
}

impl CamCraftApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial_config: AppConfig,
        cmd_tx: mpsc::UnboundedSender<UiCommand>,
        evt_rx: mpsc::UnboundedReceiver<BackendEvent>,
        frame_rx: std::sync::mpsc::Receiver<PreviewFrame>,
    ) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        cc.egui_ctx.set_zoom_factor(initial_config.ui_scale);

        let lang = initial_config.lang();
        let default_cameras = vec![
            CameraInfo {
                id: "0".to_string(),
                name: lang.pick("Trasera Principal (0)", "Main Rear (0)").to_string(),
                facing: "back".to_string(),
                max_zoom: 8.0,
                has_flash: true,
                resolutions: vec![
                    "1920x1080".to_string(),
                    "1280x720".to_string(),
                    "640x480".to_string(),
                ],
            },
            CameraInfo {
                id: "1".to_string(),
                name: lang.pick("Frontal (1)", "Front (1)").to_string(),
                facing: "front".to_string(),
                max_zoom: 4.0,
                has_flash: false,
                resolutions: vec!["1920x1080".to_string(), "1280x720".to_string()],
            },
        ];

        let mut logs = VecDeque::new();
        logs.push_back(
            lang.pick(
                "CamCraft iniciado. Listo para conectar por USB (con auto-inicio de app) o Wi-Fi.",
                "CamCraft started. Ready to connect via USB (with app auto-launch) or Wi-Fi.",
            )
            .to_string(),
        );

        let mode = if initial_config.use_wifi {
            ConnectionMode::Wifi
        } else {
            ConnectionMode::UsbAdb
        };

        let logo_texture = eframe::icon_data::from_png_bytes(crate::APP_ICON_PNG)
            .ok()
            .map(|icon| {
                let img = egui::ColorImage::from_rgba_unmultiplied(
                    [icon.width as usize, icon.height as usize],
                    &icon.rgba,
                );
                cc.egui_ctx
                    .load_texture("camcraft_logo", img, egui::TextureOptions::LINEAR)
            });

        Self {
            cmd_tx,
            evt_rx,
            frame_rx,
            lang,
            explicit_lang: initial_config.language,
            mode,
            wifi_host: initial_config.wifi_host,
            port: initial_config.port,
            port_input: initial_config.port.to_string(),
            pairing_pin: initial_config.pairing_pin,
            auto_launch_usb: initial_config.auto_launch_usb,
            auto_reconnect: initial_config.auto_reconnect,
            connection_state: ConnectionState::Disconnected,
            adb_devices: Vec::new(),
            selected_adb_serial: None,
            wifi_devices: Vec::new(),
            vcam_devices: Vec::new(),
            selected_vcam_path: None,
            camcraft_vcam_present: false,
            vcam_module_installed: false,
            permanent_vcam_installed: false,
            detected_distro: None,
            show_vcam_setup_modal: false,
            vcam_setup_busy: false,
            vcam_progress_line: None,
            vcam_setup_feedback: None,
            vmic_ready: false,
            available_cameras: default_cameras,
            settings: initial_config.settings,
            local_audio_gain: initial_config.local_audio_gain,
            local_audio_muted: initial_config.local_audio_muted,
            check_updates_on_startup: initial_config.check_updates_on_startup,
            show_event_log: initial_config.show_event_log,
            ui_scale: initial_config.ui_scale,
            show_settings_modal: false,
            test_pattern: false,
            update_checking: false,
            available_update: None,
            show_update_modal: false,
            update_installing: false,
            update_progress: 0.0,
            update_status_text: None,
            update_installed_ready_restart: false,
            update_error: None,
            dirty_since: None,
            telemetry: TelemetrySnapshot::default(),
            logo_texture,
            preview_texture: None,
            preview_dims: None,
            logs,
        }
    }

    fn snapshot_config(&self) -> AppConfig {
        AppConfig {
            language: self.explicit_lang,
            settings: self.settings.clone(),
            use_wifi: self.mode == ConnectionMode::Wifi,
            wifi_host: self.wifi_host.clone(),
            port: self.port,
            pairing_pin: self.pairing_pin.clone(),
            auto_launch_usb: self.auto_launch_usb,
            auto_reconnect: self.auto_reconnect,
            local_audio_gain: self.local_audio_gain,
            local_audio_muted: self.local_audio_muted,
            check_updates_on_startup: self.check_updates_on_startup,
            show_event_log: self.show_event_log,
            ui_scale: self.ui_scale,
        }
    }

    fn mark_dirty(&mut self) {
        self.dirty_since = Some(Instant::now());
    }

    fn flush_config_if_due(&mut self, force: bool) {
        let should_save = match self.dirty_since {
            Some(ts) => force || ts.elapsed() >= SAVE_DEBOUNCE,
            None => false,
        };
        if should_save {
            self.dirty_since = None;
            if let Err(e) = config::save(&self.snapshot_config()) {
                self.push_log(tr!(
                    self.lang,
                    "No se pudo guardar la configuración: {}",
                    "Failed to save configuration: {}",
                    e
                ));
            }
        }
    }

    fn set_language(&mut self, new_lang: Lang, ctx: &egui::Context) {
        if self.lang == new_lang && self.explicit_lang == Some(new_lang) {
            return;
        }
        self.lang = new_lang;
        self.explicit_lang = Some(new_lang);
        let _ = self.cmd_tx.send(UiCommand::SetLanguage(new_lang));
        let title = format!(
            "CamCraft v{} — {}",
            env!("CARGO_PKG_VERSION"),
            new_lang.pick("Cámara y Micrófono Remoto", "Remote Camera & Microphone")
        );
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        self.mark_dirty();
        self.flush_config_if_due(true);
    }

    fn push_log(&mut self, line: String) {
        if self.logs.len() >= MAX_LOG_LINES {
            self.logs.pop_front();
        }
        self.logs.push_back(line);
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok(evt) = self.evt_rx.try_recv() {
            match evt {
                BackendEvent::ConnectionChanged(st) => self.connection_state = st,
                BackendEvent::AdbDevicesUpdated(devs) => {
                    let current_still_exists = self
                        .selected_adb_serial
                        .as_ref()
                        .map_or(false, |s| devs.iter().any(|d| &d.serial == s));
                    if !current_still_exists {
                        self.selected_adb_serial = devs.first().map(|d| d.serial.clone());
                    }
                    self.adb_devices = devs;
                }
                BackendEvent::WifiDevicesUpdated(devs) => {
                    self.wifi_devices = devs;
                }
                BackendEvent::VirtualCamerasUpdated {
                    devices,
                    camcraft_vcam_present,
                    module_installed,
                    permanent_installed,
                    distro,
                } => {
                    self.camcraft_vcam_present = camcraft_vcam_present;
                    self.vcam_module_installed = module_installed;
                    self.permanent_vcam_installed = permanent_installed;
                    self.detected_distro = Some(distro);

                    let preferred = devices
                        .iter()
                        .find(|d| d.name.to_lowercase().contains("camcraft"))
                        .or_else(|| devices.first())
                        .map(|d| d.path.clone());

                    if self.selected_vcam_path.is_none() || camcraft_vcam_present {
                        if let Some(camcraft_dev) = devices
                            .iter()
                            .find(|d| d.name.to_lowercase().contains("camcraft"))
                        {
                            self.selected_vcam_path = Some(camcraft_dev.path.clone());
                        } else if self.selected_vcam_path.is_none() {
                            self.selected_vcam_path = preferred;
                        }
                    }
                    self.vcam_devices = devices;
                }
                BackendEvent::PromptVirtualCameraSetup => {
                    self.show_vcam_setup_modal = true;
                }
                BackendEvent::VirtualCameraSetupProgress(line) => {
                    self.vcam_progress_line = Some(line);
                }
                BackendEvent::VirtualCameraSetupFinished { success, message } => {
                    self.vcam_setup_busy = false;
                    self.vcam_progress_line = None;
                    if success {
                        self.show_vcam_setup_modal = false;
                        self.vcam_setup_feedback = None;
                    } else {
                        self.vcam_setup_feedback = Some((false, message));
                    }
                }
                BackendEvent::VirtualMicStatus(ok) => self.vmic_ready = ok,
                BackendEvent::DeviceCapabilities {
                    device_model,
                    cameras,
                } => {
                    self.telemetry.device_model = Some(device_model);
                    if !cameras.is_empty() {
                        self.available_cameras = cameras;
                    }
                }
                BackendEvent::SettingsSyncedFromDevice(remote_settings) => {
                    self.settings = remote_settings;
                    self.mark_dirty();
                }
                BackendEvent::TelemetryUpdated(t) => self.telemetry = t,
                BackendEvent::UpdateCheckFinished { manual, result } => {
                    self.update_checking = false;
                    match result {
                        Ok(Some(upd)) => {
                            self.update_error = None;
                            self.update_status_text = Some(tr!(
                                self.lang,
                                "Nueva versión disponible: v{}",
                                "New version available: v{}",
                                upd.version
                            ));
                            self.available_update = Some(upd);
                            self.show_update_modal = true;
                        }
                        Ok(None) => {
                            self.update_error = None;
                            if manual {
                                self.update_status_text = Some(
                                    self.lang
                                        .pick(
                                            "Ya tienes la última versión.",
                                            "You already have the latest version.",
                                        )
                                        .to_string(),
                                );
                            }
                        }
                        Err(err) => {
                            if manual {
                                self.update_error = Some(err);
                            }
                        }
                    }
                }
                BackendEvent::UpdateInstallProgress { progress, status } => {
                    self.update_progress = progress;
                    self.update_status_text = Some(status);
                }
                BackendEvent::UpdateInstallFinished { success, message } => {
                    self.update_installing = false;
                    if success {
                        self.update_progress = 1.0;
                        self.update_error = None;
                        self.update_status_text = Some(message);
                        self.update_installed_ready_restart = true;
                    } else {
                        self.update_error = Some(message);
                    }
                }
                BackendEvent::Log(msg) => self.push_log(msg),
            }
        }

        let mut newest_frame: Option<PreviewFrame> = None;
        while let Ok(frame) = self.frame_rx.try_recv() {
            newest_frame = Some(frame);
        }
        if let Some(frame) = newest_frame {
            self.preview_dims = Some((frame.width, frame.height));
            let color_img =
                egui::ColorImage::from_rgba_unmultiplied([frame.width, frame.height], &frame.rgba);
            match self.preview_texture.as_mut() {
                Some(tex) => tex.set(color_img, egui::TextureOptions::LINEAR),
                None => {
                    self.preview_texture = Some(ctx.load_texture(
                        "camcraft_video_preview",
                        color_img,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            }
        }
    }

    fn send_updated_settings(&mut self) {
        self.mark_dirty();
        let _ = self
            .cmd_tx
            .send(UiCommand::UpdateSettings(self.settings.clone()));
    }

    fn render_settings_modal(&mut self, ctx: &egui::Context) {
        if !self.show_settings_modal {
            return;
        }

        let lang = self.lang;
        let mut open = self.show_settings_modal;
        egui::Window::new(lang.pick("Configuración", "Settings"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(420.0)
            .show(ctx, |ui| {
                // 1. Idioma
                ui.heading(lang.pick("Idioma", "Language"));
                ui.add_space(4.0);
                let mut chosen_lang = self.lang;
                ui.horizontal(|ui| {
                    for l in Lang::ALL {
                        ui.selectable_value(&mut chosen_lang, l, l.native_name());
                    }
                });
                if chosen_lang != self.lang {
                    self.set_language(chosen_lang, ctx);
                }

                ui.add_space(8.0);
                ui.separator();

                // 2. Tamaño de la interfaz
                ui.heading(lang.pick("Tamaño de la interfaz", "Interface scale"));
                ui.add_space(4.0);
                let mut scale_changed = false;
                ui.horizontal(|ui| {
                    for (val, label) in [
                        (0.85f32, "85%"),
                        (1.0, "100%"),
                        (1.15, "115%"),
                        (1.30, "130%"),
                        (1.50, "150%"),
                    ] {
                        let selected = (self.ui_scale - val).abs() < 0.02;
                        if ui.selectable_label(selected, label).clicked() {
                            self.ui_scale = val;
                            scale_changed = true;
                        }
                    }
                });
                if ui
                    .add(
                        egui::Slider::new(&mut self.ui_scale, 0.75..=1.75)
                            .fixed_decimals(2)
                            .text(lang.pick("Escala", "Scale")),
                    )
                    .changed()
                {
                    scale_changed = true;
                }
                if scale_changed {
                    ctx.set_zoom_factor(self.ui_scale);
                    self.mark_dirty();
                }

                ui.add_space(8.0);
                ui.separator();

                // 3. Conexión
                ui.heading(lang.pick("Conexión", "Connection"));
                ui.add_space(4.0);
                if ui
                    .checkbox(
                        &mut self.auto_reconnect,
                        lang.pick(
                            "Reconectar automáticamente si se pierde la conexión",
                            "Auto-reconnect on connection drop",
                        ),
                    )
                    .changed()
                {
                    let _ = self
                        .cmd_tx
                        .send(UiCommand::SetAutoReconnect(self.auto_reconnect));
                    self.mark_dirty();
                }

                ui.add_space(8.0);
                ui.separator();

                // 4. Actualizaciones
                ui.heading(lang.pick("Actualizaciones", "Updates"));
                ui.add_space(4.0);
                if ui
                    .checkbox(
                        &mut self.check_updates_on_startup,
                        lang.pick(
                            "Buscar actualizaciones al iniciar",
                            "Check for updates on startup",
                        ),
                    )
                    .changed()
                {
                    self.mark_dirty();
                }

                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!self.update_checking && !self.update_installing, |ui| {
                        if ui
                            .button(lang.pick("Buscar actualizaciones", "Check for updates"))
                            .clicked()
                        {
                            self.update_checking = true;
                            self.update_error = None;
                            self.update_status_text = None;
                            let _ = self
                                .cmd_tx
                                .send(UiCommand::CheckForUpdates { manual: true });
                        }
                    });
                    if self.update_checking {
                        ui.spinner();
                    }
                });

                if let Some(err) = &self.update_error {
                    ui.colored_label(egui::Color32::from_rgb(255, 110, 110), err);
                } else if let Some(status) = &self.update_status_text {
                    ui.small(status);
                }

                ui.add_space(8.0);
                ui.separator();

                // 4. Acerca de
                ui.heading(lang.pick("Acerca de", "About"));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if let Some(logo) = &self.logo_texture {
                        ui.image(egui::load::SizedTexture::new(
                            logo.id(),
                            egui::vec2(36.0, 36.0),
                        ));
                    }
                    ui.vertical(|ui| {
                        ui.strong(format!("CamCraft v{CURRENT_VERSION}"));
                        let subtitle = if cfg!(target_os = "windows") {
                            lang.pick(
                                "Cámara web y micrófono remoto desde Android para Windows",
                                "Remote webcam & microphone from Android for Windows",
                            )
                        } else {
                            lang.pick(
                                "Cámara web y micrófono remoto desde Android para Linux",
                                "Remote webcam & microphone from Android for Linux",
                            )
                        };
                        ui.small(subtitle);
                    });
                });
                ui.add_space(4.0);
                let repo_url = format!("https://github.com/{GITHUB_REPO}");
                if ui
                    .button(tr!(
                        lang,
                        "Abrir repositorio en GitHub ({})",
                        "Open GitHub repository ({})",
                        GITHUB_REPO
                    ))
                    .clicked()
                {
                    updater::open_url_in_browser(&repo_url);
                }
            });
        self.show_settings_modal = open;
    }

    fn render_update_modal(&mut self, ctx: &egui::Context) {
        if !self.show_update_modal {
            return;
        }
        let Some(upd) = self.available_update.clone() else {
            self.show_update_modal = false;
            return;
        };

        let lang = self.lang;
        egui::Window::new(tr!(
            lang,
            "Actualización disponible (v{})",
            "Update available (v{})",
            upd.version
        ))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .default_width(480.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.strong(tr!(
                    lang,
                    "Versión actual: v{}  →  Nueva: v{}",
                    "Current version: v{}  →  New: v{}",
                    CURRENT_VERSION,
                    upd.version
                ));
            });

            let method_desc = match &upd.install_kind {
                UpdateInstallKind::RpmPackage => tr!(
                    lang,
                    "Paquete RPM: {}",
                    "RPM package: {}",
                    upd.asset_name.as_deref().unwrap_or("camcraft.rpm")
                ),
                UpdateInstallKind::DebPackage => tr!(
                    lang,
                    "Paquete DEB: {}",
                    "DEB package: {}",
                    upd.asset_name.as_deref().unwrap_or("camcraft.deb")
                ),
                UpdateInstallKind::StandaloneBinary(_) => tr!(
                    lang,
                    "Binario Linux: {}",
                    "Linux binary: {}",
                    upd.asset_name.as_deref().unwrap_or("camcraft-pc")
                ),
                UpdateInstallKind::BrowserOnly => lang
                    .pick(
                        "Descarga manual desde GitHub Releases",
                        "Manual download from GitHub Releases",
                    )
                    .to_string(),
            };
            ui.small(method_desc);

            if !upd.release_notes.is_empty() {
                ui.add_space(6.0);
                ui.strong(lang.pick("Novedades:", "Release notes:"));
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(160.0)
                        .show(ui, |ui| {
                            ui.label(&upd.release_notes);
                        });
                });
            }

            if self.update_installing {
                ui.add_space(8.0);
                ui.add(
                    egui::ProgressBar::new(self.update_progress.clamp(0.0, 1.0))
                        .show_percentage(),
                );
                if let Some(status) = &self.update_status_text {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.colored_label(egui::Color32::YELLOW, status);
                    });
                }
            }

            if self.update_installed_ready_restart {
                ui.add_space(8.0);
                if let Some(msg) = &self.update_status_text {
                    ui.colored_label(egui::Color32::LIGHT_GREEN, msg);
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(lang.pick("Reiniciar ahora", "Restart now"))
                        .clicked()
                    {
                        self.flush_config_if_due(true);
                        if updater::restart_current_app().is_ok() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                    if ui.button(lang.pick("Cerrar", "Close")).clicked() {
                        self.show_update_modal = false;
                    }
                });
            } else {
                if let Some(err) = &self.update_error {
                    ui.add_space(6.0);
                    ui.colored_label(egui::Color32::from_rgb(255, 110, 110), err);
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_enabled_ui(!self.update_installing, |ui| {
                    ui.horizontal(|ui| {
                        if upd.asset_url.is_some()
                            && ui
                                .button(lang.pick(
                                    "Descargar e instalar",
                                    "Download and install",
                                ))
                                .clicked()
                        {
                            self.update_installing = true;
                            self.update_progress = 0.0;
                            self.update_error = None;
                            let _ = self.cmd_tx.send(UiCommand::InstallUpdate(upd.clone()));
                        }

                        if ui
                            .button(lang.pick("Abrir en GitHub", "Open on GitHub"))
                            .clicked()
                        {
                            updater::open_url_in_browser(&upd.html_url);
                        }

                        if ui.button(lang.pick("Más tarde", "Later")).clicked() {
                            self.show_update_modal = false;
                        }
                    });
                });
            }
        });
    }

    fn render_vcam_setup_modal(&mut self, ctx: &egui::Context) {
        if !self.show_vcam_setup_modal {
            return;
        }

        let lang = self.lang;
        let needs_pkg_install = !self.vcam_module_installed;
        let title = if needs_pkg_install {
            lang.pick(
                "Instalar Driver de Cámara Virtual (v4l2loopback)",
                "Install Virtual Camera Driver (v4l2loopback)",
            )
        } else {
            lang.pick(
                "Activar Cámara Web Virtual (v4l2loopback)",
                "Enable Virtual Webcam (v4l2loopback)",
            )
        };

        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(520.0)
            .show(ctx, |ui| {
                if needs_pkg_install {
                    ui.colored_label(
                        egui::Color32::from_rgb(255, 210, 100),
                        lang.pick(
                            "Aviso: El módulo del kernel 'v4l2loopback' no está instalado en tu sistema.",
                            "Notice: The 'v4l2loopback' kernel module is not installed on your system.",
                        ),
                    );
                    ui.add_space(4.0);

                    if let Some(distro) = &self.detected_distro {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.strong(lang.pick("Sistema detectado:", "Detected OS:"));
                                ui.label(format!(
                                    "{} (Kernel {})",
                                    distro.pretty_name, distro.kernel_release
                                ));
                            });
                            ui.add_space(2.0);
                            ui.strong(lang.pick(
                                "Paquetes que se instalarán:",
                                "Packages to install:",
                            ));
                            ui.label(distro.packages_summary(lang));

                            if let Some(script) = &distro.install_script {
                                ui.add_space(4.0);
                                egui::CollapsingHeader::new(lang.pick(
                                    "Ver comandos de instalación exactos",
                                    "View exact installation commands",
                                ))
                                .show(ui, |ui| {
                                    ui.monospace(script);
                                });
                            }
                        });
                    }

                    ui.add_space(8.0);
                    ui.label(lang.pick(
                        "Con tu permiso, CamCraft instalará automáticamente esta dependencia del sistema \
                         y activará la cámara virtual. Se abrirá la ventana de contraseña de Linux (Polkit) una sola vez.",
                        "With your permission, CamCraft will automatically install this system dependency \
                         and enable the virtual camera. The Linux password dialog (Polkit) will appear once.",
                    ));
                } else {
                    ui.label(lang.pick(
                        "El módulo 'v4l2loopback' ya está instalado en tu sistema, pero aún no está activo en esta sesión.",
                        "The 'v4l2loopback' module is already installed on your system, but not loaded for this session yet.",
                    ));
                }

                ui.add_space(8.0);
                ui.strong(lang.pick(
                    "Elige cómo deseas continuar:",
                    "Choose how you want to proceed:",
                ));
                ui.add_space(6.0);

                let can_auto_install = !needs_pkg_install
                    || self
                        .detected_distro
                        .as_ref()
                        .and_then(|d| d.install_script.as_ref())
                        .is_some();

                ui.add_enabled_ui(!self.vcam_setup_busy && can_auto_install, |ui| {
                    let session_btn = if needs_pkg_install {
                        lang.pick(
                            "1. Aceptar: Instalar driver e iniciar cámara solo por esta sesión",
                            "1. Accept: Install driver and start camera for this session only",
                        )
                    } else {
                        lang.pick(
                            "1. Iniciar cámara solo ahora (únicamente por esta sesión)",
                            "1. Start camera now (this session only)",
                        )
                    };

                    if ui.button(session_btn).clicked() {
                        self.vcam_setup_busy = true;
                        self.vcam_setup_feedback = None;
                        let _ = self.cmd_tx.send(UiCommand::SetupVirtualCamera {
                            mode: VcamSetupMode::SessionOnly,
                            install_missing_package: needs_pkg_install,
                        });
                    }
                    ui.small(lang.pick(
                        "Activa CamCraft Camera ahora; al apagar la PC no se cargará sola.",
                        "Enables CamCraft Camera now; it won't auto-load after reboot.",
                    ));

                    ui.add_space(6.0);

                    let perm_btn = if needs_pkg_install {
                        lang.pick(
                            "2. Aceptar: Instalar driver y dejar cámara permanente al iniciar Linux",
                            "2. Accept: Install driver and enable permanently on Linux boot",
                        )
                    } else {
                        lang.pick(
                            "2. Instalar de manera permanente (cargar siempre al iniciar Linux)",
                            "2. Install permanently (auto-load on Linux boot)",
                        )
                    };

                    if ui.button(perm_btn).clicked() {
                        self.vcam_setup_busy = true;
                        self.vcam_setup_feedback = None;
                        let _ = self.cmd_tx.send(UiCommand::SetupVirtualCamera {
                            mode: VcamSetupMode::PermanentOnBoot,
                            install_missing_package: needs_pkg_install,
                        });
                    }
                    ui.small(lang.pick(
                        "Guarda la configuración en /etc/modules-load.d y /etc/modprobe.d para no volver a preguntar.",
                        "Saves config to /etc/modules-load.d and /etc/modprobe.d so it won't ask again.",
                    ));
                });

                ui.add_space(8.0);
                ui.separator();

                ui.add_enabled_ui(!self.vcam_setup_busy, |ui| {
                    if ui
                        .button(lang.pick(
                            "Cancelar / Ahora no (usar solo vista previa en la app)",
                            "Cancel / Not now (use in-app preview only)",
                        ))
                        .clicked()
                    {
                        self.show_vcam_setup_modal = false;
                        self.vcam_setup_feedback = None;
                    }
                });

                if self.vcam_setup_busy {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        let progress = self.vcam_progress_line.as_deref().unwrap_or_else(|| {
                            lang.pick("Procesando instalación...", "Processing installation...")
                        });
                        ui.colored_label(egui::Color32::YELLOW, progress);
                    });
                    if needs_pkg_install {
                        ui.small(lang.pick(
                            "La descarga y compilación del módulo del kernel (akmods/dkms) puede tardar entre 1 y 2 minutos.",
                            "Downloading and compiling the kernel module (akmods/dkms) may take 1–2 minutes.",
                        ));
                    }
                }

                if let Some((ok, msg)) = &self.vcam_setup_feedback {
                    ui.add_space(6.0);
                    let color = if *ok {
                        egui::Color32::LIGHT_GREEN
                    } else {
                        egui::Color32::from_rgb(255, 110, 110)
                    };
                    ui.colored_label(color, msg);
                }
            });
    }

    fn render_top_connection_bar(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        ui.horizontal_wrapped(|ui| {
            if let Some(logo) = &self.logo_texture {
                ui.image(egui::load::SizedTexture::new(
                    logo.id(),
                    egui::vec2(22.0, 22.0),
                ));
            }
            ui.heading("CamCraft");
            ui.separator();

            let prev_mode = self.mode.clone();
            ui.selectable_value(&mut self.mode, ConnectionMode::UsbAdb, "USB (ADB)");
            ui.selectable_value(&mut self.mode, ConnectionMode::Wifi, "Wi-Fi");
            if self.mode != prev_mode {
                self.mark_dirty();
            }
            ui.separator();

            match self.mode {
                ConnectionMode::UsbAdb => {
                    let selected_label = self
                        .selected_adb_serial
                        .as_ref()
                        .and_then(|s| self.adb_devices.iter().find(|d| &d.serial == s))
                        .map(|d| format!("{} ({}) [{}]", d.model, d.serial, d.state))
                        .unwrap_or_else(|| {
                            lang.pick("Auto-detectar por USB", "Auto-detect over USB")
                                .to_string()
                        });

                    egui::ComboBox::from_label(lang.pick("Móvil", "Phone"))
                        .selected_text(selected_label)
                        .show_ui(ui, |ui| {
                            for dev in &self.adb_devices {
                                let text = format!("{} ({}) [{}]", dev.model, dev.serial, dev.state);
                                ui.selectable_value(
                                    &mut self.selected_adb_serial,
                                    Some(dev.serial.clone()),
                                    text,
                                );
                            }
                        });

                    if ui
                        .checkbox(
                            &mut self.auto_launch_usb,
                            lang.pick("Auto-iniciar app en móvil", "Auto-launch phone app"),
                        )
                        .on_hover_text(lang.pick(
                            "Abre CamCraft y arranca el servidor en el teléfono automáticamente por USB sin tocarlo.",
                            "Opens CamCraft and starts the server on the phone automatically over USB.",
                        ))
                        .changed()
                    {
                        self.mark_dirty();
                    }
                }
                ConnectionMode::Wifi => {
                    let matched_wifi = self
                        .wifi_devices
                        .iter()
                        .find(|d| d.host == self.wifi_host.trim() && d.port == self.port)
                        .map(|d| format!("{} ({}:{})", d.name, d.host, d.port))
                        .unwrap_or_else(|| {
                            if self.wifi_devices.is_empty() {
                                lang.pick("Buscando en red...", "Scanning network...")
                                    .to_string()
                            } else {
                                tr!(
                                    lang,
                                    "{} detectado(s)",
                                    "{} discovered",
                                    self.wifi_devices.len()
                                )
                            }
                        });

                    let mut wifi_picked = false;
                    egui::ComboBox::from_id_salt("wifi_mdns_devices")
                        .selected_text(matched_wifi)
                        .show_ui(ui, |ui| {
                            if self.wifi_devices.is_empty() {
                                ui.label(lang.pick(
                                    "Ningún teléfono anunciado por mDNS",
                                    "No phone advertised via mDNS",
                                ));
                            } else {
                                for dev in &self.wifi_devices {
                                    let selected =
                                        dev.host == self.wifi_host.trim() && dev.port == self.port;
                                    let label = format!("{} ({}:{})", dev.name, dev.host, dev.port);
                                    if ui.selectable_label(selected, label).clicked() {
                                        self.wifi_host = dev.host.clone();
                                        self.port = dev.port;
                                        self.port_input = dev.port.to_string();
                                        wifi_picked = true;
                                    }
                                }
                            }
                        });
                    if wifi_picked {
                        self.mark_dirty();
                    }

                    ui.label(lang.pick("IP Android:", "Android IP:"));
                    if ui
                        .add(egui::TextEdit::singleline(&mut self.wifi_host).desired_width(130.0))
                        .changed()
                    {
                        self.mark_dirty();
                    }
                }
            }

            ui.label(lang.pick("Puerto:", "Port:"));
            let port_resp = ui.add(
                egui::TextEdit::singleline(&mut self.port_input)
                    .desired_width(54.0)
                    .char_limit(5)
                    .hint_text("7878"),
            );
            if port_resp.changed() {
                self.port_input.retain(|c| c.is_ascii_digit());
                if let Ok(parsed) = self.port_input.parse::<u16>() {
                    if parsed >= 1024 {
                        self.port = parsed;
                        self.mark_dirty();
                    }
                }
            }
            if port_resp.lost_focus() {
                self.port_input = self.port.to_string();
            }

            ui.label("PIN:");
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.pairing_pin)
                        .desired_width(62.0)
                        .char_limit(6)
                        .hint_text("000000"),
                )
                .on_hover_text(lang.pick(
                    "PIN de 6 dígitos que aparece en la app de CamCraft en tu teléfono",
                    "6-digit PIN shown in the CamCraft app on your phone",
                ))
                .changed()
            {
                self.mark_dirty();
            }

            let is_connected_or_busy = matches!(
                self.connection_state,
                ConnectionState::Connected(_) | ConnectionState::Connecting(_)
            );

            if !is_connected_or_busy {
                if ui.button(lang.pick("Conectar", "Connect")).clicked() {
                    match self.mode {
                        ConnectionMode::UsbAdb => {
                            let _ = self.cmd_tx.send(UiCommand::ConnectUsb {
                                serial: self.selected_adb_serial.clone(),
                                port: self.port,
                                pin: self.pairing_pin.clone(),
                                auto_launch_app: self.auto_launch_usb,
                            });
                        }
                        ConnectionMode::Wifi => {
                            let _ = self.cmd_tx.send(UiCommand::ConnectWifi {
                                host: self.wifi_host.clone(),
                                port: self.port,
                                pin: self.pairing_pin.clone(),
                            });
                        }
                    }
                }
            } else if ui.button(lang.pick("Desconectar", "Disconnect")).clicked() {
                let _ = self.cmd_tx.send(UiCommand::Disconnect);
            }

            if ui.button(lang.pick("Refrescar", "Refresh")).clicked() {
                let _ = self.cmd_tx.send(UiCommand::RefreshSystemDevices);
            }

            if ui
                .selectable_label(
                    self.show_event_log,
                    lang.pick("Registro", "Logs"),
                )
                .on_hover_text(lang.pick(
                    "Mostrar u ocultar el panel de registro de eventos",
                    "Show or hide the event log panel",
                ))
                .clicked()
            {
                self.show_event_log = !self.show_event_log;
                self.mark_dirty();
            }

            ui.separator();

            if ui
                .selectable_label(
                    self.show_settings_modal,
                    lang.pick("⚙ Configuración", "⚙ Settings"),
                )
                .on_hover_text(lang.pick(
                    "Idioma, tamaño de interfaz, actualizaciones y Acerca de",
                    "Language, interface scale, updates, and About",
                ))
                .clicked()
            {
                self.show_settings_modal = !self.show_settings_modal;
            }

            if let Some(upd) = &self.available_update {
                if !self.show_update_modal {
                    ui.separator();
                    let label = tr!(
                        lang,
                        "Actualizar a v{}",
                        "Update to v{}",
                        upd.version
                    );
                    if ui
                        .button(egui::RichText::new(label).color(egui::Color32::LIGHT_GREEN))
                        .clicked()
                    {
                        self.show_update_modal = true;
                    }
                }
            }

            ui.separator();
            let (status_text, status_color) = match &self.connection_state {
                ConnectionState::Disconnected => (
                    lang.pick("Desconectado", "Disconnected").to_string(),
                    egui::Color32::GRAY,
                ),
                ConnectionState::Connecting(t) => (
                    tr!(lang, "Conectando a {}...", "Connecting to {}...", t),
                    egui::Color32::YELLOW,
                ),
                ConnectionState::Connected(t) => (
                    tr!(lang, "Conectado: {} [AES-256]", "Connected: {} [AES-256]", t),
                    egui::Color32::LIGHT_GREEN,
                ),
                ConnectionState::Error(e) => (
                    tr!(lang, "Error: {}", "Error: {}", e),
                    egui::Color32::from_rgb(255, 110, 110),
                ),
            };
            ui.colored_label(status_color, status_text);
        });
    }

    fn render_right_controls(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        egui::ScrollArea::vertical().show(ui, |ui| {
            let outputs_heading = if cfg!(target_os = "windows") {
                lang.pick("Salidas Virtuales (Windows)", "Virtual Outputs (Windows)")
            } else {
                lang.pick("Salidas Virtuales (Linux)", "Virtual Outputs (Linux)")
            };
            ui.heading(outputs_heading);
            ui.add_space(4.0);

            if cfg!(target_os = "windows") {
                if self.camcraft_vcam_present {
                    ui.colored_label(
                        egui::Color32::LIGHT_GREEN,
                        lang.pick(
                            "Cámara virtual: ACTIVA (CamCraft Camera DirectShow)",
                            "Virtual camera: ACTIVE (CamCraft Camera DirectShow)",
                        ),
                    );
                } else {
                    ui.colored_label(
                        egui::Color32::YELLOW,
                        lang.pick(
                            "Cámara virtual: NO REGISTRADA (camcraft-vcam.dll)",
                            "Virtual camera: NOT REGISTERED (camcraft-vcam.dll)",
                        ),
                    );
                    ui.add_enabled_ui(!self.vcam_setup_busy, |ui| {
                        if ui
                            .button(lang.pick(
                                "Registrar cámara virtual (DirectShow)...",
                                "Register virtual camera (DirectShow)...",
                            ))
                            .clicked()
                        {
                            self.vcam_setup_busy = true;
                            self.vcam_setup_feedback = None;
                            let _ = self.cmd_tx.send(UiCommand::SetupVirtualCamera {
                                mode: VcamSetupMode::PermanentOnBoot,
                                install_missing_package: true,
                            });
                        }
                    });
                    if self.vcam_setup_busy {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            let progress = self.vcam_progress_line.as_deref().unwrap_or_else(|| {
                                lang.pick("Registrando DLL...", "Registering DLL...")
                            });
                            ui.colored_label(egui::Color32::YELLOW, progress);
                        });
                    }
                    if let Some((ok, msg)) = &self.vcam_setup_feedback {
                        let color = if *ok {
                            egui::Color32::LIGHT_GREEN
                        } else {
                            egui::Color32::from_rgb(255, 110, 110)
                        };
                        ui.colored_label(color, msg);
                    }
                }

                if self.vmic_ready {
                    ui.colored_label(
                        egui::Color32::LIGHT_GREEN,
                        lang.pick(
                            "Micrófono virtual: ACTIVO (WASAPI → VB-Cable)",
                            "Virtual mic: ACTIVE (WASAPI → VB-Cable)",
                        ),
                    );
                } else {
                    ui.colored_label(
                        egui::Color32::YELLOW,
                        lang.pick(
                            "Micrófono virtual: VB-Cable no detectado (WASAPI)",
                            "Virtual mic: VB-Cable not detected (WASAPI)",
                        ),
                    );
                    if ui
                        .small_button(lang.pick(
                            "Descargar VB-Cable (gratis)...",
                            "Download VB-Cable (free)...",
                        ))
                        .clicked()
                    {
                        updater::open_url_in_browser("https://vb-audio.com/Cable/");
                    }
                }
            } else {
                let current_vcam_label = self
                    .selected_vcam_path
                    .as_ref()
                    .and_then(|p| self.vcam_devices.iter().find(|d| &d.path == p))
                    .map(|d| format!("{} ({})", d.path, d.name))
                    .unwrap_or_else(|| lang.pick("Ninguna activa", "None active").to_string());

                let prev_vcam = self.selected_vcam_path.clone();
                egui::ComboBox::from_label("V4L2")
                    .selected_text(current_vcam_label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.selected_vcam_path,
                            None,
                            lang.pick("Desactivada", "Disabled"),
                        );
                        for dev in &self.vcam_devices {
                            ui.selectable_value(
                                &mut self.selected_vcam_path,
                                Some(dev.path.clone()),
                                format!("{} ({})", dev.path, dev.name),
                            );
                        }
                    });
                if self.selected_vcam_path != prev_vcam {
                    let _ = self.cmd_tx.send(UiCommand::SelectVirtualCamera {
                        device_path: self.selected_vcam_path.clone(),
                    });
                }

                if !self.camcraft_vcam_present {
                    let btn_text = if !self.vcam_module_installed {
                        lang.pick(
                            "Instalar y activar cámara virtual...",
                            "Install and enable virtual camera...",
                        )
                    } else {
                        lang.pick("Activar cámara virtual...", "Enable virtual camera...")
                    };
                    if ui.button(btn_text).clicked() {
                        self.vcam_setup_feedback = None;
                        self.show_vcam_setup_modal = true;
                    }
                } else if !self.permanent_vcam_installed
                    && ui
                        .small_button(lang.pick(
                            "Dejar cámara virtual permanente al arranque...",
                            "Make virtual camera permanent on boot...",
                        ))
                        .clicked()
                {
                    self.vcam_setup_feedback = None;
                    self.show_vcam_setup_modal = true;
                }

                let mic_label = if self.vmic_ready {
                    (
                        lang.pick(
                            "Micrófono virtual: ACTIVO (CamCraft Mic)",
                            "Virtual mic: ACTIVE (CamCraft Mic)",
                        ),
                        egui::Color32::LIGHT_GREEN,
                    )
                } else {
                    (
                        lang.pick(
                            "Micrófono virtual: NO DISPONIBLE (verifica PipeWire/pactl)",
                            "Virtual mic: UNAVAILABLE (check PipeWire/pactl)",
                        ),
                        egui::Color32::YELLOW,
                    )
                };
                ui.colored_label(mic_label.1, mic_label.0);
            }

            if ui
                .checkbox(
                    &mut self.test_pattern,
                    lang.pick(
                        "Señal de prueba (sin teléfono)",
                        "Test pattern (without phone)",
                    ),
                )
                .changed()
            {
                let _ = self.cmd_tx.send(UiCommand::SetTestPattern(self.test_pattern));
            }

            ui.separator();
            ui.heading(lang.pick("Control de Cámara", "Camera Controls"));
            ui.add_space(4.0);

            let mut changed = false;

            let selected_cam_name = self
                .available_cameras
                .iter()
                .find(|c| c.id == self.settings.camera_id)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| {
                    tr!(lang, "Cámara {}", "Camera {}", self.settings.camera_id)
                });

            let max_zoom = self
                .available_cameras
                .iter()
                .find(|c| c.id == self.settings.camera_id)
                .map(|c| c.max_zoom)
                .unwrap_or(8.0)
                .max(1.0);

            egui::ComboBox::from_label(lang.pick("Lente", "Lens"))
                .selected_text(selected_cam_name)
                .show_ui(ui, |ui| {
                    for cam in &self.available_cameras {
                        if ui
                            .selectable_value(
                                &mut self.settings.camera_id,
                                cam.id.clone(),
                                &cam.name,
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    }
                });

            let current_res = format!("{}x{}", self.settings.width, self.settings.height);
            egui::ComboBox::from_label(lang.pick("Resolución", "Resolution"))
                .selected_text(&current_res)
                .show_ui(ui, |ui| {
                    for (w, h, label) in [
                        (1920, 1080, "1920x1080 (1080p)"),
                        (1280, 720, "1280x720 (720p)"),
                        (640, 480, "640x480 (480p)"),
                    ] {
                        let selected = self.settings.width == w && self.settings.height == h;
                        if ui.selectable_label(selected, label).clicked() {
                            self.settings.width = w;
                            self.settings.height = h;
                            changed = true;
                        }
                    }
                });

            ui.horizontal(|ui| {
                ui.label("FPS:");
                for fps in [24u32, 30, 60] {
                    if ui
                        .selectable_value(&mut self.settings.fps, fps, format!("{fps}"))
                        .changed()
                    {
                        changed = true;
                    }
                }
            });

            if ui
                .add(
                    egui::Slider::new(&mut self.settings.bitrate_kbps, 1_000..=16_000)
                        .text("Bitrate (kbps)"),
                )
                .changed()
            {
                changed = true;
            }

            if ui
                .add(egui::Slider::new(&mut self.settings.zoom, 1.0..=max_zoom).text("Zoom"))
                .changed()
            {
                changed = true;
            }

            if ui
                .add(
                    egui::Slider::new(&mut self.settings.exposure_ev, -4..=4)
                        .text(lang.pick("Exposición EV", "Exposure EV")),
                )
                .changed()
            {
                changed = true;
            }

            let wb_options = [
                ("auto", "Auto"),
                ("daylight", lang.pick("Luz día", "Daylight")),
                ("cloudy", lang.pick("Nublado", "Cloudy")),
                ("incandescent", lang.pick("Tungsteno", "Incandescent")),
                ("fluorescent", lang.pick("Fluorescente", "Fluorescent")),
            ];
            let current_wb_label = wb_options
                .iter()
                .find(|(k, _)| *k == self.settings.white_balance.as_str())
                .map(|(_, l)| *l)
                .unwrap_or("Auto");
            egui::ComboBox::from_label(lang.pick("Balance de blancos", "White balance"))
                .selected_text(current_wb_label)
                .show_ui(ui, |ui| {
                    for (val, label) in wb_options {
                        let selected = self.settings.white_balance == val;
                        if ui.selectable_label(selected, label).clicked() {
                            self.settings.white_balance = val.to_string();
                            changed = true;
                        }
                    }
                });

            ui.horizontal(|ui| {
                if ui
                    .checkbox(
                        &mut self.settings.video_stabilization,
                        lang.pick("Estabilización de video", "Video stabilization"),
                    )
                    .changed()
                {
                    changed = true;
                }
                if ui
                    .checkbox(
                        &mut self.settings.black_screen,
                        lang.pick("Pantalla negra", "Black screen"),
                    )
                    .on_hover_text(lang.pick(
                        "Oscurece por completo la pantalla del teléfono y pausa el visor local sin cortar el video (útil con la cámara trasera).",
                        "Turns the phone screen completely black and pauses the local viewfinder without interrupting video (useful with the rear camera).",
                    ))
                    .changed()
                {
                    changed = true;
                }
            });

            ui.horizontal(|ui| {
                if ui
                    .checkbox(
                        &mut self.settings.torch,
                        lang.pick("Linterna / Flash", "Torch / Flash"),
                    )
                    .changed()
                {
                    changed = true;
                }
                if ui
                    .checkbox(
                        &mut self.settings.auto_focus,
                        lang.pick("Auto-enfoque", "Auto-focus"),
                    )
                    .changed()
                {
                    changed = true;
                }
            });

            ui.horizontal(|ui| {
                if ui
                    .button(lang.pick("Enfocar ahora", "Focus now"))
                    .clicked()
                {
                    let _ = self.cmd_tx.send(UiCommand::TriggerAutofocus);
                }
                if ui
                    .button(lang.pick("Forzar Keyframe", "Force Keyframe"))
                    .clicked()
                {
                    let _ = self.cmd_tx.send(UiCommand::RequestKeyframe);
                }
            });

            ui.add_space(6.0);
            ui.label(lang.pick("Orientación y Espejo:", "Orientation & Mirror:"));
            ui.horizontal(|ui| {
                for deg in [0u16, 90, 180, 270] {
                    if ui
                        .selectable_value(&mut self.settings.rotation_deg, deg, format!("{deg}°"))
                        .changed()
                    {
                        changed = true;
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui
                    .checkbox(
                        &mut self.settings.mirror_horizontal,
                        lang.pick("Espejo H", "Mirror H"),
                    )
                    .changed()
                {
                    changed = true;
                }
                if ui
                    .checkbox(
                        &mut self.settings.mirror_vertical,
                        lang.pick("Espejo V", "Mirror V"),
                    )
                    .changed()
                {
                    changed = true;
                }
            });

            if changed {
                self.send_updated_settings();
            }

            ui.separator();
            ui.heading(lang.pick("Audio (Micrófono)", "Audio (Microphone)"));
            ui.add_space(4.0);

            if ui
                .checkbox(
                    &mut self.settings.audio_enabled,
                    lang.pick(
                        "Capturar micrófono del teléfono",
                        "Capture phone microphone",
                    ),
                )
                .changed()
            {
                self.send_updated_settings();
            }

            let mut local_audio_changed = false;
            if ui
                .checkbox(
                    &mut self.local_audio_muted,
                    lang.pick("Silenciar en PC (Mute)", "Mute on PC"),
                )
                .changed()
            {
                local_audio_changed = true;
            }
            if ui
                .add(
                    egui::Slider::new(&mut self.local_audio_gain, 0.0..=3.0)
                        .text(lang.pick("Ganancia", "Gain")),
                )
                .changed()
            {
                local_audio_changed = true;
            }
            if local_audio_changed {
                self.mark_dirty();
                let _ = self.cmd_tx.send(UiCommand::SetLocalAudioGain {
                    gain: self.local_audio_gain,
                    muted: self.local_audio_muted,
                });
            }

            ui.add(
                egui::ProgressBar::new(self.telemetry.audio_peak_level.clamp(0.0, 1.0))
                    .text(lang.pick("Nivel de entrada", "Input level")),
            );

            ui.separator();
            ui.heading(lang.pick("Telemetría", "Telemetry"));
            egui::Grid::new("telemetry_grid")
                .num_columns(2)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    ui.label(lang.pick("Modelo:", "Model:"));
                    ui.label(self.telemetry.device_model.as_deref().unwrap_or("—"));
                    ui.end_row();

                    ui.label(lang.pick("Batería:", "Battery:"));
                    let bat = match self.telemetry.battery_percent {
                        Some(p) if self.telemetry.charging => tr!(
                            lang,
                            "{}% (Cargando)",
                            "{}% (Charging)",
                            p
                        ),
                        Some(p) => format!("{p}%"),
                        None => "—".to_string(),
                    };
                    ui.label(bat);
                    ui.end_row();

                    ui.label(lang.pick("Latencia RTT:", "RTT Latency:"));
                    ui.label(
                        self.telemetry
                            .rtt_ms
                            .map(|ms| format!("{ms:.1} ms"))
                            .unwrap_or_else(|| "—".to_string()),
                    );
                    ui.end_row();

                    ui.label("FPS / Bitrate:");
                    ui.label(format!(
                        "{:.1} fps / {} kbps",
                        self.telemetry.actual_fps, self.telemetry.video_bitrate_kbps
                    ));
                    ui.end_row();

                    ui.label(lang.pick("Paquetes V / A:", "Packets V / A:"));
                    ui.label(format!(
                        "{} / {}",
                        self.telemetry.received_video_packets,
                        self.telemetry.received_audio_packets
                    ));
                    ui.end_row();
                });
        });
    }

    fn render_center_preview(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let avail = ui.available_size();
        if let (Some(tex), Some((w, h))) = (&self.preview_texture, self.preview_dims) {
            let aspect = (w as f32) / (h.max(1) as f32);
            let mut draw_w = avail.x;
            let mut draw_h = draw_w / aspect;
            if draw_h > avail.y {
                draw_h = avail.y;
                draw_w = draw_h * aspect;
            }
            ui.centered_and_justified(|ui| {
                ui.image(egui::load::SizedTexture::new(
                    tex.id(),
                    egui::vec2(draw_w.max(16.0), draw_h.max(16.0)),
                ));
            });
        } else {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(avail.y * 0.35);
                    ui.heading(lang.pick("Sin señal de video activa", "No active video signal"));
                    ui.label(lang.pick(
                        "Conecta tu Android por USB (inicia la app sola en el móvil) o Wi-Fi, o activa 'Señal de prueba'.",
                        "Connect your Android via USB (auto-launches the phone app) or Wi-Fi, or enable 'Test pattern'.",
                    ));
                });
            });
        }
    }
}

impl eframe::App for CamCraftApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);
        self.flush_config_if_due(false);
        self.render_settings_modal(ctx);
        self.render_vcam_setup_modal(ctx);
        self.render_update_modal(ctx);

        let lang = self.lang;

        egui::TopBottomPanel::top("camcraft_top_bar").show(ctx, |ui| {
            self.render_top_connection_bar(ui);
        });

        if self.show_event_log {
            egui::TopBottomPanel::bottom("camcraft_logs")
                .resizable(true)
                .default_height(105.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.strong(lang.pick("Registro de eventos", "Event log"));
                        if ui.small_button(lang.pick("Limpiar", "Clear")).clicked() {
                            self.logs.clear();
                        }
                        if ui.small_button(lang.pick("Ocultar ✕", "Hide ✕")).clicked() {
                            self.show_event_log = false;
                            self.mark_dirty();
                        }
                    });
                    egui::ScrollArea::vertical()
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for line in &self.logs {
                                ui.monospace(line);
                            }
                        });
                });
        }

        egui::SidePanel::right("camcraft_controls")
            .resizable(true)
            .default_width(340.0)
            .show(ctx, |ui| {
                self.render_right_controls(ui);
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            self.render_center_preview(ui);
        });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.flush_config_if_due(true);
    }
}
