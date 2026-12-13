use crate::outputs::vcam_linux::DistroDetection;
use crate::outputs::VirtualDeviceInfo;
use crate::protocol::{CameraInfo, StreamSettings, DEFAULT_PORT};
use crate::state::{
    BackendEvent, ConnectionMode, ConnectionState, PreviewFrame, TelemetrySnapshot, UiCommand,
    VcamSetupMode,
};
use crate::transport::adb::AdbDevice;
use std::collections::VecDeque;
use tokio::sync::mpsc;

const MAX_LOG_LINES: usize = 200;

pub struct CamCraftApp {
    cmd_tx: mpsc::UnboundedSender<UiCommand>,
    evt_rx: mpsc::UnboundedReceiver<BackendEvent>,
    frame_rx: std::sync::mpsc::Receiver<PreviewFrame>,

    mode: ConnectionMode,
    wifi_host: String,
    port: u16,
    auto_launch_usb: bool,
    connection_state: ConnectionState,

    adb_devices: Vec<AdbDevice>,
    selected_adb_serial: Option<String>,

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
    test_pattern: bool,

    telemetry: TelemetrySnapshot,
    preview_texture: Option<egui::TextureHandle>,
    preview_dims: Option<(usize, usize)>,
    logs: VecDeque<String>,
}

impl CamCraftApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        cmd_tx: mpsc::UnboundedSender<UiCommand>,
        evt_rx: mpsc::UnboundedReceiver<BackendEvent>,
        frame_rx: std::sync::mpsc::Receiver<PreviewFrame>,
    ) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());

        let default_cameras = vec![
            CameraInfo {
                id: "0".to_string(),
                name: "Trasera Principal (0)".to_string(),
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
                name: "Frontal (1)".to_string(),
                facing: "front".to_string(),
                max_zoom: 4.0,
                has_flash: false,
                resolutions: vec!["1920x1080".to_string(), "1280x720".to_string()],
            },
        ];

        let mut logs = VecDeque::new();
        logs.push_back(
            "CamCraft iniciado. Listo para conectar por USB (con auto-inicio de app) o Wi-Fi."
                .to_string(),
        );

        Self {
            cmd_tx,
            evt_rx,
            frame_rx,
            mode: ConnectionMode::UsbAdb,
            wifi_host: "192.168.1.50".to_string(),
            port: DEFAULT_PORT,
            auto_launch_usb: true,
            connection_state: ConnectionState::Disconnected,
            adb_devices: Vec::new(),
            selected_adb_serial: None,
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
            settings: StreamSettings::default(),
            local_audio_gain: 1.0,
            local_audio_muted: false,
            test_pattern: false,
            telemetry: TelemetrySnapshot::default(),
            preview_texture: None,
            preview_dims: None,
            logs,
        }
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
                }
                BackendEvent::TelemetryUpdated(t) => self.telemetry = t,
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

    fn send_updated_settings(&self) {
        let _ = self
            .cmd_tx
            .send(UiCommand::UpdateSettings(self.settings.clone()));
    }

    fn render_vcam_setup_modal(&mut self, ctx: &egui::Context) {
        if !self.show_vcam_setup_modal {
            return;
        }

        let needs_pkg_install = !self.vcam_module_installed;
        let title = if needs_pkg_install {
            "Instalar Driver de Cámara Virtual (v4l2loopback)"
        } else {
            "Activar Cámara Web Virtual (v4l2loopback)"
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
                        "Aviso: El módulo del kernel 'v4l2loopback' no está instalado en tu sistema.",
                    );
                    ui.add_space(4.0);

                    if let Some(distro) = &self.detected_distro {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.strong("Sistema detectado:");
                                ui.label(format!(
                                    "{} (Kernel {})",
                                    distro.pretty_name, distro.kernel_release
                                ));
                            });
                            ui.add_space(2.0);
                            ui.strong("Paquetes que se instalarán:");
                            ui.label(&distro.packages_summary);

                            if let Some(script) = &distro.install_script {
                                ui.add_space(4.0);
                                egui::CollapsingHeader::new("Ver comandos de instalación exactos")
                                    .show(ui, |ui| {
                                        ui.monospace(script);
                                    });
                            }
                        });
                    }

                    ui.add_space(8.0);
                    ui.label(
                        "Con tu permiso, CamCraft instalará automáticamente esta dependencia del sistema \
                         y activará la cámara virtual. Se abrirá la ventana de contraseña de Linux (Polkit) una sola vez.",
                    );
                } else {
                    ui.label(
                        "El módulo 'v4l2loopback' ya está instalado en tu sistema, pero aún no está activo en esta sesión.",
                    );
                }

                ui.add_space(8.0);
                ui.strong("Elige cómo deseas continuar:");
                ui.add_space(6.0);

                let can_auto_install = !needs_pkg_install
                    || self
                        .detected_distro
                        .as_ref()
                        .and_then(|d| d.install_script.as_ref())
                        .is_some();

                ui.add_enabled_ui(!self.vcam_setup_busy && can_auto_install, |ui| {
                    let session_btn = if needs_pkg_install {
                        "1. Aceptar: Instalar driver e iniciar cámara solo por esta sesión"
                    } else {
                        "1. Iniciar cámara solo ahora (únicamente por esta sesión)"
                    };

                    if ui.button(session_btn).clicked() {
                        self.vcam_setup_busy = true;
                        self.vcam_setup_feedback = None;
                        let _ = self.cmd_tx.send(UiCommand::SetupVirtualCamera {
                            mode: VcamSetupMode::SessionOnly,
                            install_missing_package: needs_pkg_install,
                        });
                    }
                    ui.small("Activa CamCraft Camera ahora; al apagar la PC no se cargará sola.");

                    ui.add_space(6.0);

                    let perm_btn = if needs_pkg_install {
                        "2. Aceptar: Instalar driver y dejar cámara permanente al iniciar Linux"
                    } else {
                        "2. Instalar de manera permanente (cargar siempre al iniciar Linux)"
                    };

                    if ui.button(perm_btn).clicked() {
                        self.vcam_setup_busy = true;
                        self.vcam_setup_feedback = None;
                        let _ = self.cmd_tx.send(UiCommand::SetupVirtualCamera {
                            mode: VcamSetupMode::PermanentOnBoot,
                            install_missing_package: needs_pkg_install,
                        });
                    }
                    ui.small(
                        "Guarda la configuración en /etc/modules-load.d y /etc/modprobe.d para no volver a preguntar.",
                    );
                });

                ui.add_space(8.0);
                ui.separator();

                ui.add_enabled_ui(!self.vcam_setup_busy, |ui| {
                    if ui
                        .button("Cancelar / Ahora no (usar solo vista previa en la app)")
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
                        let progress = self
                            .vcam_progress_line
                            .as_deref()
                            .unwrap_or("Procesando instalación...");
                        ui.colored_label(egui::Color32::YELLOW, progress);
                    });
                    if needs_pkg_install {
                        ui.small(
                            "La descarga y compilación del módulo del kernel (akmods/dkms) puede tardar entre 1 y 2 minutos.",
                        );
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
        ui.horizontal_wrapped(|ui| {
            ui.heading("CamCraft");
            ui.separator();

            ui.selectable_value(&mut self.mode, ConnectionMode::UsbAdb, "USB (ADB)");
            ui.selectable_value(&mut self.mode, ConnectionMode::Wifi, "Wi-Fi");
            ui.separator();

            match self.mode {
                ConnectionMode::UsbAdb => {
                    let selected_label = self
                        .selected_adb_serial
                        .as_ref()
                        .and_then(|s| self.adb_devices.iter().find(|d| &d.serial == s))
                        .map(|d| format!("{} ({}) [{}]", d.model, d.serial, d.state))
                        .unwrap_or_else(|| "Auto-detectar por USB".to_string());

                    egui::ComboBox::from_label("Móvil")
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

                    ui.checkbox(&mut self.auto_launch_usb, "Auto-iniciar app en móvil")
                        .on_hover_text(
                            "Abre CamCraft y arranca el servidor en el teléfono automáticamente por USB sin tocarlo.",
                        );
                }
                ConnectionMode::Wifi => {
                    ui.label("IP Android:");
                    ui.add(egui::TextEdit::singleline(&mut self.wifi_host).desired_width(130.0));
                }
            }

            ui.label("Puerto:");
            ui.add(egui::DragValue::new(&mut self.port).range(1024..=65535));

            let is_connected_or_busy = matches!(
                self.connection_state,
                ConnectionState::Connected(_) | ConnectionState::Connecting(_)
            );

            if !is_connected_or_busy {
                if ui.button("Conectar").clicked() {
                    match self.mode {
                        ConnectionMode::UsbAdb => {
                            let _ = self.cmd_tx.send(UiCommand::ConnectUsb {
                                serial: self.selected_adb_serial.clone(),
                                port: self.port,
                                auto_launch_app: self.auto_launch_usb,
                            });
                        }
                        ConnectionMode::Wifi => {
                            let _ = self.cmd_tx.send(UiCommand::ConnectWifi {
                                host: self.wifi_host.clone(),
                                port: self.port,
                            });
                        }
                    }
                }
            } else if ui.button("Desconectar").clicked() {
                let _ = self.cmd_tx.send(UiCommand::Disconnect);
            }

            if ui.button("Refrescar").clicked() {
                let _ = self.cmd_tx.send(UiCommand::RefreshSystemDevices);
            }

            ui.separator();
            let (status_text, status_color) = match &self.connection_state {
                ConnectionState::Disconnected => ("Desconectado".to_string(), egui::Color32::GRAY),
                ConnectionState::Connecting(t) => {
                    (format!("Conectando a {t}..."), egui::Color32::YELLOW)
                }
                ConnectionState::Connected(t) => {
                    (format!("Conectado: {t}"), egui::Color32::LIGHT_GREEN)
                }
                ConnectionState::Error(e) => {
                    (format!("Error: {e}"), egui::Color32::from_rgb(255, 110, 110))
                }
            };
            ui.colored_label(status_color, status_text);
        });
    }

    fn render_right_controls(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading("Salidas Virtuales (Linux)");
            ui.add_space(4.0);

            let current_vcam_label = self
                .selected_vcam_path
                .as_ref()
                .and_then(|p| self.vcam_devices.iter().find(|d| &d.path == p))
                .map(|d| format!("{} ({})", d.path, d.name))
                .unwrap_or_else(|| "Ninguna activa".to_string());

            let prev_vcam = self.selected_vcam_path.clone();
            egui::ComboBox::from_label("V4L2")
                .selected_text(current_vcam_label)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.selected_vcam_path, None, "Desactivada");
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
                    "Instalar y activar cámara virtual..."
                } else {
                    "Activar cámara virtual..."
                };
                if ui.button(btn_text).clicked() {
                    self.vcam_setup_feedback = None;
                    self.show_vcam_setup_modal = true;
                }
            } else if !self.permanent_vcam_installed
                && ui
                    .small_button("Dejar cámara virtual permanente al arranque...")
                    .clicked()
            {
                self.vcam_setup_feedback = None;
                self.show_vcam_setup_modal = true;
            }

            let mic_label = if self.vmic_ready {
                (
                    "Micrófono virtual: ACTIVO (CamCraft Mic)",
                    egui::Color32::LIGHT_GREEN,
                )
            } else {
                (
                    "Micrófono virtual: NO DISPONIBLE (verifica PipeWire/pactl)",
                    egui::Color32::YELLOW,
                )
            };
            ui.colored_label(mic_label.1, mic_label.0);

            if ui
                .checkbox(&mut self.test_pattern, "Señal de prueba (sin teléfono)")
                .changed()
            {
                let _ = self.cmd_tx.send(UiCommand::SetTestPattern(self.test_pattern));
            }

            ui.separator();
            ui.heading("Control de Cámara");
            ui.add_space(4.0);

            let mut changed = false;

            let selected_cam_name = self
                .available_cameras
                .iter()
                .find(|c| c.id == self.settings.camera_id)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| format!("Cámara {}", self.settings.camera_id));

            let max_zoom = self
                .available_cameras
                .iter()
                .find(|c| c.id == self.settings.camera_id)
                .map(|c| c.max_zoom)
                .unwrap_or(8.0)
                .max(1.0);

            egui::ComboBox::from_label("Lente")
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
            egui::ComboBox::from_label("Resolución")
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
                .add(egui::Slider::new(&mut self.settings.exposure_ev, -4..=4).text("Exposición EV"))
                .changed()
            {
                changed = true;
            }

            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut self.settings.torch, "Linterna / Flash")
                    .changed()
                {
                    changed = true;
                }
                if ui
                    .checkbox(&mut self.settings.auto_focus, "Auto-enfoque")
                    .changed()
                {
                    changed = true;
                }
            });

            ui.horizontal(|ui| {
                if ui.button("Enfocar ahora").clicked() {
                    let _ = self.cmd_tx.send(UiCommand::TriggerAutofocus);
                }
                if ui.button("Forzar Keyframe").clicked() {
                    let _ = self.cmd_tx.send(UiCommand::RequestKeyframe);
                }
            });

            ui.add_space(6.0);
            ui.label("Orientación y Espejo:");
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
                    .checkbox(&mut self.settings.mirror_horizontal, "Espejo H")
                    .changed()
                {
                    changed = true;
                }
                if ui
                    .checkbox(&mut self.settings.mirror_vertical, "Espejo V")
                    .changed()
                {
                    changed = true;
                }
            });

            if changed {
                self.send_updated_settings();
            }

            ui.separator();
            ui.heading("Audio (Micrófono)");
            ui.add_space(4.0);

            if ui
                .checkbox(&mut self.settings.audio_enabled, "Capturar micrófono del teléfono")
                .changed()
            {
                self.send_updated_settings();
            }

            let mut local_audio_changed = false;
            if ui
                .checkbox(&mut self.local_audio_muted, "Silenciar en PC (Mute)")
                .changed()
            {
                local_audio_changed = true;
            }
            if ui
                .add(egui::Slider::new(&mut self.local_audio_gain, 0.0..=3.0).text("Ganancia"))
                .changed()
            {
                local_audio_changed = true;
            }
            if local_audio_changed {
                let _ = self.cmd_tx.send(UiCommand::SetLocalAudioGain {
                    gain: self.local_audio_gain,
                    muted: self.local_audio_muted,
                });
            }

            ui.add(
                egui::ProgressBar::new(self.telemetry.audio_peak_level.clamp(0.0, 1.0))
                    .text("Nivel de entrada"),
            );

            ui.separator();
            ui.heading("Telemetría");
            egui::Grid::new("telemetry_grid")
                .num_columns(2)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    ui.label("Modelo:");
                    ui.label(self.telemetry.device_model.as_deref().unwrap_or("—"));
                    ui.end_row();

                    ui.label("Batería:");
                    let bat = match self.telemetry.battery_percent {
                        Some(p) if self.telemetry.charging => format!("{p}% (Cargando)"),
                        Some(p) => format!("{p}%"),
                        None => "—".to_string(),
                    };
                    ui.label(bat);
                    ui.end_row();

                    ui.label("Latencia RTT:");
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

                    ui.label("Paquetes V / A:");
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
                    ui.heading("Sin señal de video activa");
                    ui.label(
                        "Conecta tu Android por USB (inicia la app sola en el móvil) o Wi-Fi, o activa 'Señal de prueba'.",
                    );
                });
            });
        }
    }
}

impl eframe::App for CamCraftApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);
        self.render_vcam_setup_modal(ctx);

        egui::TopBottomPanel::top("camcraft_top_bar").show(ctx, |ui| {
            self.render_top_connection_bar(ui);
        });

        egui::TopBottomPanel::bottom("camcraft_logs")
            .resizable(true)
            .default_height(105.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.strong("Registro de eventos");
                    if ui.small_button("Limpiar").clicked() {
                        self.logs.clear();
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
}
