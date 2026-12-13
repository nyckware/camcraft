pub mod adb;
pub mod mdns;

use crate::config::AppConfig;
use crate::crypto::{CipherChannel, ClientHandshakeState};
use crate::i18n::Lang;
use crate::media::{process_pcm_s16le, NativeH264Decoder, RawYuv420Frame};
use crate::outputs::vcam_linux::{
    detect_linux_distro, discover_v4l2_devices, has_camcraft_v4l2_device,
    is_permanent_vcam_installed, is_v4l2loopback_module_installed, setup_or_install_vcam,
    LinuxV4l2Camera,
};
use crate::outputs::vmic_linux::{ensure_camcraft_virtual_mic, LinuxPulseVirtualMic};
use crate::outputs::{VirtualCamera, VirtualMic};
use crate::protocol::{ControlMessage, Packet, PacketType, StreamSettings, FLAG_AUDIO_OPUS};
use crate::state::{
    BackendEvent, ConnectionState, PreviewFrame, TelemetrySnapshot, UiCommand, VcamSetupMode,
};
use crate::tr;
use crate::updater;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

fn now_micros() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64
}

struct EncryptedWriter {
    writer: tokio::net::tcp::OwnedWriteHalf,
    cipher: CipherChannel,
}

impl EncryptedWriter {
    async fn send(&mut self, pkt: &Packet) -> anyhow::Result<()> {
        pkt.write_encrypted(&mut self.writer, &mut self.cipher).await
    }
}

#[derive(Debug, Clone)]
enum ReconnectTarget {
    Usb {
        serial: Option<String>,
        port: u16,
        pin: String,
    },
    Wifi {
        host: String,
        port: u16,
        pin: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnectOutcome {
    Connected,
    AuthFailed,
    Failed,
}

pub async fn run_backend_loop(
    initial_config: AppConfig,
    mut cmd_rx: mpsc::UnboundedReceiver<UiCommand>,
    evt_tx: mpsc::UnboundedSender<BackendEvent>,
    frame_tx: std::sync::mpsc::SyncSender<PreviewFrame>,
    egui_ctx: egui::Context,
) {
    let mut lang: Lang = initial_config.lang();
    let mut current_settings = initial_config.settings;
    let mut auto_reconnect: bool = initial_config.auto_reconnect;
    let mut last_target: Option<ReconnectTarget> = None;
    let mut reconnect_due: Option<Instant> = None;
    let mut local_audio_gain: f32 = initial_config.local_audio_gain;
    let mut local_audio_muted: bool = initial_config.local_audio_muted;
    let mut active_vcam: Option<Box<dyn VirtualCamera>> = None;
    let mut active_vmic: Option<Box<dyn VirtualMic>> = None;
    let mut test_pattern_enabled = false;
    let mut test_tick: u64 = 0;

    mdns::spawn_mdns_browser(evt_tx.clone(), egui_ctx.clone());

    let distro_info = detect_linux_distro();
    let (vcam_done_tx, mut vcam_done_rx) = mpsc::unbounded_channel::<Result<String, String>>();

    let mut tcp_writer: Option<EncryptedWriter> = None;
    let (net_pkt_tx, mut net_pkt_rx) = mpsc::channel::<Result<Packet, String>>(256);
    let mut reader_abort: Option<tokio::task::AbortHandle> = None;

    let mut decoder: Option<NativeH264Decoder> = None;
    let mut last_keyframe_req: Option<Instant> = None;
    let mut telemetry = TelemetrySnapshot::default();
    let mut pcm_scratch = Vec::with_capacity(4096);

    refresh_system_devices(
        &evt_tx,
        &mut active_vcam,
        &mut active_vmic,
        &distro_info,
        lang,
        true,
    )
    .await;
    egui_ctx.request_repaint();

    if initial_config.check_updates_on_startup {
        let evt_tx_upd = evt_tx.clone();
        let ctx_upd = egui_ctx.clone();
        let startup_lang = lang;
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1200)).await;
            let res = updater::check_for_updates(startup_lang)
                .await
                .map_err(|e| format!("{e}"));
            let _ = evt_tx_upd.send(BackendEvent::UpdateCheckFinished {
                manual: false,
                result: res,
            });
            ctx_upd.request_repaint();
        });
    }

    let mut tick_interval = tokio::time::interval(Duration::from_millis(33));
    let mut ping_interval = tokio::time::interval(Duration::from_secs(1));
    let mut last_ping_sent: Option<(u64, Instant)> = None;

    loop {
        tokio::select! {
            Some(cmd) = cmd_rx.recv() => {
                match cmd {
                    UiCommand::SetLanguage(new_lang) => {
                        lang = new_lang;
                    }
                    UiCommand::SetAutoReconnect(enabled) => {
                        auto_reconnect = enabled;
                        if !enabled {
                            reconnect_due = None;
                        }
                    }
                    UiCommand::RefreshSystemDevices => {
                        refresh_system_devices(
                            &evt_tx,
                            &mut active_vcam,
                            &mut active_vmic,
                            &distro_info,
                            lang,
                            false,
                        ).await;
                        egui_ctx.request_repaint();
                    }
                    UiCommand::SetupVirtualCamera { mode, install_missing_package } => {
                        let permanent = matches!(mode, VcamSetupMode::PermanentOnBoot);
                        let action_desc = match (install_missing_package, permanent) {
                            (true, true) => lang.pick(
                                "Instalando v4l2loopback en el sistema y configurando cámara permanente...",
                                "Installing v4l2loopback on the system and configuring permanent virtual camera...",
                            ),
                            (true, false) => lang.pick(
                                "Instalando v4l2loopback en el sistema e iniciando cámara para esta sesión...",
                                "Installing v4l2loopback on the system and starting camera for this session...",
                            ),
                            (false, true) => lang.pick(
                                "Configurando cámara virtual permanente al arranque...",
                                "Configuring permanent virtual camera on boot...",
                            ),
                            (false, false) => lang.pick(
                                "Iniciando cámara virtual para la sesión actual...",
                                "Starting virtual camera for the current session...",
                            ),
                        };
                        let _ = evt_tx.send(BackendEvent::Log(action_desc.to_string()));
                        let _ = evt_tx.send(BackendEvent::VirtualCameraSetupProgress(
                            lang.pick(
                                "Esperando contraseña de administrador (Polkit)...",
                                "Waiting for administrator password (Polkit)...",
                            )
                            .to_string()
                        ));
                        egui_ctx.request_repaint();

                        let evt_tx_clone = evt_tx.clone();
                        let ctx_clone = egui_ctx.clone();
                        let done_tx = vcam_done_tx.clone();
                        let distro_clone = distro_info.clone();
                        let task_lang = lang;

                        tokio::spawn(async move {
                            let res = setup_or_install_vcam(
                                install_missing_package,
                                permanent,
                                &distro_clone,
                                task_lang,
                                |line| {
                                    let _ = evt_tx_clone.send(BackendEvent::Log(line.clone()));
                                    let _ = evt_tx_clone.send(BackendEvent::VirtualCameraSetupProgress(line));
                                    ctx_clone.request_repaint();
                                },
                            )
                            .await;

                            match res {
                                Ok(()) => {
                                    let ok_msg = if permanent {
                                        task_lang.pick(
                                            "Cámara virtual instalada y configurada de forma permanente.",
                                            "Virtual camera installed and configured permanently.",
                                        )
                                    } else {
                                        task_lang.pick(
                                            "Cámara virtual instalada y activa para esta sesión.",
                                            "Virtual camera installed and active for this session.",
                                        )
                                    };
                                    let _ = done_tx.send(Ok(ok_msg.to_string()));
                                }
                                Err(e) => {
                                    let _ = done_tx.send(Err(format!("{e}")));
                                }
                            }
                        });
                    }
                    UiCommand::SelectVirtualCamera { device_path } => {
                        active_vcam = None;
                        if let Some(path) = device_path {
                            match LinuxV4l2Camera::open(&path) {
                                Ok(cam) => {
                                    let _ = evt_tx.send(BackendEvent::Log(tr!(
                                        lang,
                                        "Cámara virtual seleccionada: {}",
                                        "Virtual camera selected: {}",
                                        path
                                    )));
                                    active_vcam = Some(Box::new(cam));
                                }
                                Err(e) => {
                                    let _ = evt_tx.send(BackendEvent::Log(tr!(
                                        lang,
                                        "Error abriendo {}: {}",
                                        "Failed to open {}: {}",
                                        path,
                                        e
                                    )));
                                }
                            }
                        }
                        egui_ctx.request_repaint();
                    }
                    UiCommand::SetTestPattern(enabled) => {
                        test_pattern_enabled = enabled;
                        let msg = if enabled {
                            lang.pick(
                                "Patrón de prueba activado (enviando a vista previa y v4l2loopback)",
                                "Test pattern enabled (sending to preview and v4l2loopback)",
                            )
                        } else {
                            lang.pick("Patrón de prueba detenido", "Test pattern stopped")
                        };
                        let _ = evt_tx.send(BackendEvent::Log(msg.to_string()));
                        egui_ctx.request_repaint();
                    }
                    UiCommand::SetLocalAudioGain { gain, muted } => {
                        local_audio_gain = gain;
                        local_audio_muted = muted;
                    }
                    UiCommand::ConnectUsb { serial, port, pin, auto_launch_app } => {
                        disconnect_current(&mut tcp_writer, &mut reader_abort, &mut decoder);
                        last_target = None;
                        reconnect_due = None;

                        let resolved_serial = match resolve_usb_target(serial, lang, &evt_tx).await {
                            Ok(s) => s,
                            Err(msg) => {
                                let _ = evt_tx.send(BackendEvent::ConnectionChanged(ConnectionState::Error(msg.clone())));
                                let _ = evt_tx.send(BackendEvent::Log(format!("USB ADB: {msg}")));
                                egui_ctx.request_repaint();
                                continue;
                            }
                        };

                        let label = format!("USB ({})", resolved_serial.as_deref().unwrap_or("auto"));
                        let _ = evt_tx.send(BackendEvent::ConnectionChanged(ConnectionState::Connecting(label.clone())));
                        egui_ctx.request_repaint();

                        if auto_launch_app {
                            let _ = evt_tx.send(BackendEvent::Log(
                                lang.pick(
                                    "Iniciando CamCraft automáticamente en el teléfono por USB...",
                                    "Auto-launching CamCraft on the phone over USB...",
                                )
                                .to_string(),
                            ));
                            egui_ctx.request_repaint();
                            match adb::launch_android_app(resolved_serial.as_deref(), lang).await {
                                Ok(()) => {
                                    tokio::time::sleep(Duration::from_millis(350)).await;
                                }
                                Err(e) => {
                                    let _ = evt_tx.send(BackendEvent::Log(tr!(
                                        lang,
                                        "Aviso al auto-iniciar app Android: {} (intentando conectar igualmente...)",
                                        "Auto-launch Android app warning: {} (trying to connect anyway...)",
                                        e
                                    )));
                                }
                            }
                        }

                        match adb::setup_usb_forward(resolved_serial.as_deref(), port, lang).await {
                            Ok(()) => {
                                let addr = format!("127.0.0.1:{port}");
                                let max_attempts = if auto_launch_app { 6 } else { 2 };
                                let outcome = connect_tcp(
                                    &addr,
                                    &label,
                                    &pin,
                                    max_attempts,
                                    false,
                                    lang,
                                    &current_settings,
                                    &mut tcp_writer,
                                    &mut reader_abort,
                                    &mut decoder,
                                    &mut telemetry,
                                    &net_pkt_tx,
                                    &evt_tx,
                                ).await;
                                if outcome == ConnectOutcome::Connected {
                                    last_target = Some(ReconnectTarget::Usb {
                                        serial: resolved_serial,
                                        port,
                                        pin,
                                    });
                                }
                            }
                            Err(e) => {
                                let msg = format!("{e}");
                                let _ = evt_tx.send(BackendEvent::ConnectionChanged(ConnectionState::Error(msg.clone())));
                                let _ = evt_tx.send(BackendEvent::Log(tr!(
                                    lang,
                                    "Error USB ADB: {}",
                                    "USB ADB error: {}",
                                    msg
                                )));
                            }
                        }
                        egui_ctx.request_repaint();
                    }
                    UiCommand::ConnectWifi { host, port, pin } => {
                        disconnect_current(&mut tcp_writer, &mut reader_abort, &mut decoder);
                        last_target = None;
                        reconnect_due = None;
                        let addr = format!("{}:{port}", host.trim());
                        let label = format!("Wi-Fi ({addr})");
                        let _ = evt_tx.send(BackendEvent::ConnectionChanged(ConnectionState::Connecting(label.clone())));
                        egui_ctx.request_repaint();

                        let outcome = connect_tcp(
                            &addr,
                            &label,
                            &pin,
                            1,
                            false,
                            lang,
                            &current_settings,
                            &mut tcp_writer,
                            &mut reader_abort,
                            &mut decoder,
                            &mut telemetry,
                            &net_pkt_tx,
                            &evt_tx,
                        ).await;
                        if outcome == ConnectOutcome::Connected {
                            last_target = Some(ReconnectTarget::Wifi {
                                host: host.trim().to_string(),
                                port,
                                pin,
                            });
                        }
                        egui_ctx.request_repaint();
                    }
                    UiCommand::Disconnect => {
                        last_target = None;
                        reconnect_due = None;
                        disconnect_current(&mut tcp_writer, &mut reader_abort, &mut decoder);
                        let _ = evt_tx.send(BackendEvent::ConnectionChanged(ConnectionState::Disconnected));
                        let _ = evt_tx.send(BackendEvent::Log(
                            lang.pick("Desconectado.", "Disconnected.").to_string()
                        ));
                        egui_ctx.request_repaint();
                    }
                    UiCommand::UpdateSettings(new_settings) => {
                        let res_or_cam_changed = new_settings.width != current_settings.width
                            || new_settings.height != current_settings.height
                            || new_settings.camera_id != current_settings.camera_id;
                        current_settings = new_settings.clone();

                        if res_or_cam_changed && tcp_writer.is_some() {
                            decoder = NativeH264Decoder::new().ok();
                        }

                        if let Some(writer) = tcp_writer.as_mut() {
                            let msg = ControlMessage::ApplySettings { settings: new_settings };
                            if let Ok(pkt) = Packet::control(&msg, now_micros()) {
                                let _ = writer.send(&pkt).await;
                            }
                        }
                    }
                    UiCommand::TriggerAutofocus => {
                        if let Some(writer) = tcp_writer.as_mut() {
                            if let Ok(pkt) = Packet::control(&ControlMessage::TriggerAutofocus, now_micros()) {
                                let _ = writer.send(&pkt).await;
                            }
                        }
                    }
                    UiCommand::RequestKeyframe => {
                        if let Some(writer) = tcp_writer.as_mut() {
                            if let Ok(pkt) = Packet::control(&ControlMessage::RequestKeyframe, now_micros()) {
                                let _ = writer.send(&pkt).await;
                            }
                        }
                    }
                    UiCommand::CheckForUpdates { manual } => {
                        let evt_tx_upd = evt_tx.clone();
                        let ctx_upd = egui_ctx.clone();
                        let task_lang = lang;
                        tokio::spawn(async move {
                            let res = updater::check_for_updates(task_lang)
                                .await
                                .map_err(|e| format!("{e}"));
                            let _ = evt_tx_upd.send(BackendEvent::UpdateCheckFinished {
                                manual,
                                result: res,
                            });
                            ctx_upd.request_repaint();
                        });
                    }
                    UiCommand::InstallUpdate(update) => {
                        let evt_tx_upd = evt_tx.clone();
                        let ctx_upd = egui_ctx.clone();
                        let task_lang = lang;
                        tokio::spawn(async move {
                            let res = updater::download_and_install_update(
                                &update,
                                task_lang,
                                |progress, status| {
                                    let _ = evt_tx_upd.send(BackendEvent::UpdateInstallProgress {
                                        progress,
                                        status,
                                    });
                                    ctx_upd.request_repaint();
                                },
                            )
                            .await;

                            match res {
                                Ok(msg) => {
                                    let _ = evt_tx_upd.send(BackendEvent::Log(msg.clone()));
                                    let _ = evt_tx_upd.send(BackendEvent::UpdateInstallFinished {
                                        success: true,
                                        message: msg,
                                    });
                                }
                                Err(e) => {
                                    let err = format!("{e}");
                                    let _ = evt_tx_upd.send(BackendEvent::Log(tr!(
                                        task_lang,
                                        "Error instalando actualización: {}",
                                        "Update installation error: {}",
                                        err
                                    )));
                                    let _ = evt_tx_upd.send(BackendEvent::UpdateInstallFinished {
                                        success: false,
                                        message: err,
                                    });
                                }
                            }
                            ctx_upd.request_repaint();
                        });
                    }
                }
            }

            Some(vcam_res) = vcam_done_rx.recv() => {
                refresh_system_devices(
                    &evt_tx,
                    &mut active_vcam,
                    &mut active_vmic,
                    &distro_info,
                    lang,
                    false,
                ).await;
                match vcam_res {
                    Ok(msg) => {
                        let _ = evt_tx.send(BackendEvent::Log(msg.clone()));
                        let _ = evt_tx.send(BackendEvent::VirtualCameraSetupFinished {
                            success: true,
                            message: msg,
                        });
                    }
                    Err(err_msg) => {
                        let _ = evt_tx.send(BackendEvent::Log(tr!(
                            lang,
                            "Error en instalación/activación de cámara virtual: {}",
                            "Virtual camera setup/install error: {}",
                            err_msg
                        )));
                        let _ = evt_tx.send(BackendEvent::VirtualCameraSetupFinished {
                            success: false,
                            message: err_msg,
                        });
                    }
                }
                egui_ctx.request_repaint();
            }

            Some(pkt_res) = net_pkt_rx.recv() => {
                match pkt_res {
                    Ok(pkt) => {
                        match pkt.header.packet_type {
                            PacketType::VideoH264 => {
                                telemetry.received_video_packets += 1;
                                if decoder.is_none() {
                                    match NativeH264Decoder::new() {
                                        Ok(d) => decoder = Some(d),
                                        Err(e) => {
                                            let _ = evt_tx.send(BackendEvent::Log(tr!(
                                                lang,
                                                "Error iniciando decodificador OpenH264: {}",
                                                "Failed to initialize OpenH264 decoder: {}",
                                                e
                                            )));
                                        }
                                    }
                                }
                                if let Some(dec) = decoder.as_mut() {
                                    match dec.decode_packet(&pkt.payload) {
                                        Ok(Some(yuv)) => {
                                            dispatch_video_frame(
                                                &yuv,
                                                &current_settings,
                                                lang,
                                                &mut active_vcam,
                                                &frame_tx,
                                                &evt_tx,
                                                &egui_ctx,
                                            );
                                        }
                                        Ok(None) => {}
                                        Err(_) => {
                                            let can_request = last_keyframe_req
                                                .map_or(true, |t| t.elapsed() >= Duration::from_millis(500));
                                            if can_request {
                                                last_keyframe_req = Some(Instant::now());
                                                if let Some(writer) = tcp_writer.as_mut() {
                                                    if let Ok(req) = Packet::control(&ControlMessage::RequestKeyframe, now_micros()) {
                                                        let _ = writer.send(&req).await;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            PacketType::AudioFrame => {
                                telemetry.received_audio_packets += 1;
                                if (pkt.header.flags & FLAG_AUDIO_OPUS) == 0 {
                                    let peak = process_pcm_s16le(
                                        &pkt.payload,
                                        local_audio_gain,
                                        local_audio_muted || !current_settings.audio_enabled,
                                        &mut pcm_scratch,
                                    );
                                    telemetry.audio_peak_level = peak;
                                    if let Some(vmic) = active_vmic.as_mut() {
                                        let _ = vmic.write_pcm_s16le_48k_mono(&pcm_scratch);
                                    }
                                }
                            }
                            PacketType::ControlJson => {
                                if let Ok(ctrl) = serde_json::from_slice::<ControlMessage>(&pkt.payload) {
                                    match ctrl {
                                        ControlMessage::DeviceHello { device_model, cameras, .. } => {
                                            telemetry.device_model = Some(device_model.clone());
                                            let _ = evt_tx.send(BackendEvent::Log(tr!(
                                                lang,
                                                "Teléfono sincronizado: {}",
                                                "Phone synced: {}",
                                                device_model
                                            )));
                                            let _ = evt_tx.send(BackendEvent::DeviceCapabilities { device_model, cameras });
                                            let _ = evt_tx.send(BackendEvent::TelemetryUpdated(telemetry.clone()));
                                            egui_ctx.request_repaint();
                                        }
                                        ControlMessage::Telemetry {
                                            battery_percent,
                                            charging,
                                            device_temp_c,
                                            actual_fps,
                                            video_bitrate_kbps,
                                        } => {
                                            telemetry.battery_percent = Some(battery_percent);
                                            telemetry.charging = charging;
                                            telemetry.device_temp_c = Some(device_temp_c);
                                            telemetry.actual_fps = actual_fps;
                                            telemetry.video_bitrate_kbps = video_bitrate_kbps;
                                            let _ = evt_tx.send(BackendEvent::TelemetryUpdated(telemetry.clone()));
                                            egui_ctx.request_repaint();
                                        }
                                        ControlMessage::ApplySettings { settings } => {
                                            let res_or_cam_changed = settings.width != current_settings.width
                                                || settings.height != current_settings.height
                                                || settings.camera_id != current_settings.camera_id;
                                            current_settings = settings.clone();
                                            if res_or_cam_changed {
                                                decoder = NativeH264Decoder::new().ok();
                                            }
                                            let _ = evt_tx.send(BackendEvent::SettingsSyncedFromDevice(settings));
                                            let _ = evt_tx.send(BackendEvent::Log(
                                                lang.pick(
                                                    "Ajustes actualizados desde el teléfono.",
                                                    "Settings updated from the phone.",
                                                )
                                                .to_string(),
                                            ));
                                            egui_ctx.request_repaint();
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            PacketType::Ping => {
                                if let Some(writer) = tcp_writer.as_mut() {
                                    let pong = Packet::pong(pkt.header.timestamp_us);
                                    let _ = writer.send(&pong).await;
                                }
                            }
                            PacketType::Pong => {
                                if let Some((sent_ts, sent_inst)) = last_ping_sent {
                                    if pkt.header.timestamp_us == sent_ts {
                                        telemetry.rtt_ms = Some(sent_inst.elapsed().as_secs_f32() * 1000.0);
                                        let _ = evt_tx.send(BackendEvent::TelemetryUpdated(telemetry.clone()));
                                        egui_ctx.request_repaint();
                                    }
                                }
                            }
                            PacketType::AuthServerHello
                            | PacketType::AuthClientHello
                            | PacketType::AuthResult => {}
                        }
                    }
                    Err(err_msg) => {
                        disconnect_current(&mut tcp_writer, &mut reader_abort, &mut decoder);
                        if auto_reconnect && last_target.is_some() {
                            reconnect_due = Some(Instant::now() + Duration::from_millis(2500));
                            let _ = evt_tx.send(BackendEvent::ConnectionChanged(
                                ConnectionState::Connecting(
                                    lang.pick("Reconectando...", "Reconnecting...").to_string(),
                                ),
                            ));
                            let _ = evt_tx.send(BackendEvent::Log(tr!(
                                lang,
                                "Conexión perdida ({}). Reintentando automáticamente...",
                                "Connection lost ({}). Auto-reconnecting...",
                                err_msg
                            )));
                        } else {
                            let _ = evt_tx.send(BackendEvent::ConnectionChanged(ConnectionState::Disconnected));
                            let _ = evt_tx.send(BackendEvent::Log(tr!(
                                lang,
                                "Conexión finalizada: {}",
                                "Connection closed: {}",
                                err_msg
                            )));
                        }
                        egui_ctx.request_repaint();
                    }
                }
            }

            _ = tick_interval.tick() => {
                if tcp_writer.is_none() && test_pattern_enabled {
                    test_tick = test_tick.wrapping_add(1);
                    let yuv = RawYuv420Frame::generate_test_pattern(
                        current_settings.width as usize,
                        current_settings.height as usize,
                        test_tick,
                    );
                    dispatch_video_frame(
                        &yuv,
                        &current_settings,
                        lang,
                        &mut active_vcam,
                        &frame_tx,
                        &evt_tx,
                        &egui_ctx,
                    );
                }
            }

            _ = ping_interval.tick() => {
                if let Some(writer) = tcp_writer.as_mut() {
                    let ts = now_micros();
                    last_ping_sent = Some((ts, Instant::now()));
                    let _ = writer.send(&Packet::ping(ts)).await;
                    let _ = evt_tx.send(BackendEvent::TelemetryUpdated(telemetry.clone()));
                    egui_ctx.request_repaint();
                } else if auto_reconnect {
                    if let (Some(due), Some(target)) = (reconnect_due, last_target.clone()) {
                        if Instant::now() >= due {
                            let outcome = match target {
                                ReconnectTarget::Usb { serial, port, pin } => {
                                    match resolve_usb_target(serial, lang, &evt_tx).await {
                                        Ok(resolved) => {
                                            let label = format!("USB ({})", resolved.as_deref().unwrap_or("auto"));
                                            if adb::setup_usb_forward(resolved.as_deref(), port, lang).await.is_ok() {
                                                let addr = format!("127.0.0.1:{port}");
                                                connect_tcp(
                                                    &addr,
                                                    &label,
                                                    &pin,
                                                    2,
                                                    true,
                                                    lang,
                                                    &current_settings,
                                                    &mut tcp_writer,
                                                    &mut reader_abort,
                                                    &mut decoder,
                                                    &mut telemetry,
                                                    &net_pkt_tx,
                                                    &evt_tx,
                                                ).await
                                            } else {
                                                ConnectOutcome::Failed
                                            }
                                        }
                                        Err(_) => ConnectOutcome::Failed,
                                    }
                                }
                                ReconnectTarget::Wifi { host, port, pin } => {
                                    let addr = format!("{host}:{port}");
                                    let label = format!("Wi-Fi ({addr})");
                                    connect_tcp(
                                        &addr,
                                        &label,
                                        &pin,
                                        1,
                                        true,
                                        lang,
                                        &current_settings,
                                        &mut tcp_writer,
                                        &mut reader_abort,
                                        &mut decoder,
                                        &mut telemetry,
                                        &net_pkt_tx,
                                        &evt_tx,
                                    ).await
                                }
                            };
                            match outcome {
                                ConnectOutcome::Connected => {
                                    reconnect_due = None;
                                }
                                ConnectOutcome::AuthFailed => {
                                    last_target = None;
                                    reconnect_due = None;
                                }
                                ConnectOutcome::Failed => {
                                    reconnect_due = Some(Instant::now() + Duration::from_millis(2500));
                                }
                            }
                            egui_ctx.request_repaint();
                        }
                    }
                }
            }
        }
    }
}

async fn resolve_usb_target(
    preferred_serial: Option<String>,
    lang: Lang,
    evt_tx: &mpsc::UnboundedSender<BackendEvent>,
) -> Result<Option<String>, String> {
    let devs = adb::list_adb_devices(lang)
        .await
        .map_err(|e| tr!(lang, "No se pudo consultar ADB: {}", "Could not query ADB: {}", e))?;
    let _ = evt_tx.send(BackendEvent::AdbDevicesUpdated(devs.clone()));

    if devs.is_empty() {
        return Err(lang
            .pick(
                "No se detectó ningún teléfono por USB. Conecta el cable y activa Depuración USB.",
                "No phone detected over USB. Connect the cable and enable USB Debugging.",
            )
            .to_string());
    }

    let chosen = if let Some(pref) = preferred_serial {
        devs.iter().find(|d| d.serial == pref).cloned()
    } else {
        devs.first().cloned()
    }
    .or_else(|| devs.first().cloned());

    if let Some(dev) = chosen {
        if dev.state == "unauthorized" {
            return Err(tr!(
                lang,
                "El teléfono {} está 'unauthorized'. Desbloquéalo y acepta el permiso de Depuración USB.",
                "Phone {} is 'unauthorized'. Unlock it and accept the USB Debugging prompt.",
                dev.model
            ));
        }
        if dev.state != "device" {
            return Err(tr!(
                lang,
                "El teléfono {} está en estado '{}'.",
                "Phone {} is in '{}' state.",
                dev.model,
                dev.state
            ));
        }
        Ok(Some(dev.serial))
    } else {
        Ok(None)
    }
}

fn dispatch_video_frame(
    yuv: &RawYuv420Frame,
    settings: &StreamSettings,
    lang: Lang,
    active_vcam: &mut Option<Box<dyn VirtualCamera>>,
    frame_tx: &std::sync::mpsc::SyncSender<PreviewFrame>,
    evt_tx: &mpsc::UnboundedSender<BackendEvent>,
    egui_ctx: &egui::Context,
) {
    let rot = settings.rotation_deg;
    let mirror_h = settings.mirror_horizontal;
    let mirror_v = settings.mirror_vertical;

    if let Some(vcam) = active_vcam.as_mut() {
        let (v_w, v_h, yuyv) = yuv.to_yuyv(rot, mirror_h, mirror_v);
        if let Err(e) = vcam
            .configure(v_w, v_h)
            .and_then(|_| vcam.write_yuyv_frame(&yuyv))
        {
            let _ = evt_tx.send(BackendEvent::Log(tr!(
                lang,
                "Desactivando salida V4L2 ({}) por error: {}",
                "Disabling V4L2 output ({}) due to error: {}",
                vcam.device_path(),
                e
            )));
            *active_vcam = None;
        }
    }

    let (out_w, out_h, rgba) = yuv.to_rgba(rot, mirror_h, mirror_v);
    let _ = frame_tx.try_send(PreviewFrame {
        width: out_w,
        height: out_h,
        rgba,
    });
    egui_ctx.request_repaint();
}

async fn refresh_system_devices(
    evt_tx: &mpsc::UnboundedSender<BackendEvent>,
    active_vcam: &mut Option<Box<dyn VirtualCamera>>,
    active_vmic: &mut Option<Box<dyn VirtualMic>>,
    distro: &crate::outputs::vcam_linux::DistroDetection,
    lang: Lang,
    prompt_if_vcam_missing: bool,
) {
    match adb::list_adb_devices(lang).await {
        Ok(devs) => {
            let _ = evt_tx.send(BackendEvent::AdbDevicesUpdated(devs));
        }
        Err(e) => {
            let _ = evt_tx.send(BackendEvent::Log(tr!(
                lang,
                "ADB no disponible: {}",
                "ADB unavailable: {}",
                e
            )));
            let _ = evt_tx.send(BackendEvent::AdbDevicesUpdated(Vec::new()));
        }
    }

    let vcams = discover_v4l2_devices();
    let camcraft_vcam_present = has_camcraft_v4l2_device(&vcams);
    let module_installed = if camcraft_vcam_present {
        true
    } else {
        is_v4l2loopback_module_installed().await
    };
    let permanent_installed = is_permanent_vcam_installed();

    if active_vcam.is_none() {
        if let Some(camcraft_dev) = vcams
            .iter()
            .find(|d| d.name.to_lowercase().contains("camcraft"))
        {
            if let Ok(opened) = LinuxV4l2Camera::open(&camcraft_dev.path) {
                let _ = evt_tx.send(BackendEvent::Log(tr!(
                    lang,
                    "Cámara virtual activa: {} ({})",
                    "Virtual camera active: {} ({})",
                    camcraft_dev.path,
                    camcraft_dev.name
                )));
                *active_vcam = Some(Box::new(opened));
            }
        }
    }

    let _ = evt_tx.send(BackendEvent::VirtualCamerasUpdated {
        devices: vcams,
        camcraft_vcam_present,
        module_installed,
        permanent_installed,
        distro: distro.clone(),
    });

    if prompt_if_vcam_missing && !camcraft_vcam_present {
        let _ = evt_tx.send(BackendEvent::PromptVirtualCameraSetup);
    }

    let vmic_present = ensure_camcraft_virtual_mic().unwrap_or(false);
    if vmic_present && active_vmic.as_ref().map_or(true, |m| !m.is_active()) {
        if let Ok(mic) = LinuxPulseVirtualMic::try_start() {
            if mic.is_active() {
                let _ = evt_tx.send(BackendEvent::Log(
                    lang.pick(
                        "Micrófono virtual 'CamCraft Mic' listo automáticamente.",
                        "Virtual microphone 'CamCraft Mic' ready automatically.",
                    )
                    .to_string(),
                ));
                *active_vmic = Some(Box::new(mic));
            }
        }
    }
    let _ = evt_tx.send(BackendEvent::VirtualMicStatus(vmic_present));
}

fn disconnect_current(
    tcp_writer: &mut Option<EncryptedWriter>,
    reader_abort: &mut Option<tokio::task::AbortHandle>,
    decoder: &mut Option<NativeH264Decoder>,
) {
    *tcp_writer = None;
    if let Some(handle) = reader_abort.take() {
        handle.abort();
    }
    *decoder = None;
}

#[allow(clippy::too_many_arguments)]
async fn connect_tcp(
    addr: &str,
    label: &str,
    pin: &str,
    max_attempts: usize,
    silent_on_fail: bool,
    lang: Lang,
    settings: &StreamSettings,
    tcp_writer: &mut Option<EncryptedWriter>,
    reader_abort: &mut Option<tokio::task::AbortHandle>,
    decoder: &mut Option<NativeH264Decoder>,
    telemetry: &mut TelemetrySnapshot,
    net_pkt_tx: &mpsc::Sender<Result<Packet, String>>,
    evt_tx: &mpsc::UnboundedSender<BackendEvent>,
) -> ConnectOutcome {
    let attempts = max_attempts.max(1);
    let mut last_err = String::new();
    let mut auth_failed = false;

    for attempt in 1..=attempts {
        match tokio::time::timeout(Duration::from_secs(4), TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                let (mut read_half, mut write_half) = stream.into_split();

                // 1. Recibir AuthServerHello (ECDH P-256 + server_nonce)
                let server_hello = match tokio::time::timeout(
                    Duration::from_millis(2500),
                    Packet::read_from(&mut read_half),
                )
                .await
                {
                    Ok(Ok(pkt)) if pkt.header.packet_type == PacketType::AuthServerHello => pkt,
                    Ok(Ok(_)) => {
                        last_err = lang
                            .pick(
                                "El teléfono usa una versión antigua del protocolo sin cifrado. Actualiza el APK.",
                                "The phone uses an older unencrypted protocol. Please update the Android APK.",
                            )
                            .to_string();
                        break;
                    }
                    Ok(Err(e)) => {
                        last_err = tr!(
                            lang,
                            "El servidor del teléfono aún no responde ({})",
                            "Phone server is not responding yet ({})",
                            e
                        );
                        if attempt < attempts {
                            tokio::time::sleep(Duration::from_millis(350)).await;
                            continue;
                        }
                        break;
                    }
                    Err(_) => {
                        last_err = lang
                            .pick(
                                "Tiempo de espera agotado esperando saludo del teléfono",
                                "Timed out waiting for phone handshake",
                            )
                            .to_string();
                        if attempt < attempts {
                            tokio::time::sleep(Duration::from_millis(350)).await;
                            continue;
                        }
                        break;
                    }
                };

                // 2. Calcular secreto compartido ECDH + prueba HMAC con el PIN y enviar AuthClientHello
                let hs = match ClientHandshakeState::from_server_hello(&server_hello.payload, pin) {
                    Ok(h) => h,
                    Err(e) => {
                        last_err = format!("{e}");
                        break;
                    }
                };
                let client_hello =
                    Packet::auth_client_hello(hs.client_hello_payload.clone(), now_micros());
                if let Err(e) = client_hello.write_to(&mut write_half).await {
                    last_err = tr!(
                        lang,
                        "Error enviando autenticación: {}",
                        "Failed sending authentication: {}",
                        e
                    );
                    break;
                }

                // 3. Verificar AuthResult del teléfono
                let auth_result = match tokio::time::timeout(
                    Duration::from_millis(2500),
                    Packet::read_from(&mut read_half),
                )
                .await
                {
                    Ok(Ok(pkt)) if pkt.header.packet_type == PacketType::AuthResult => pkt,
                    _ => {
                        auth_failed = true;
                        last_err = lang
                            .pick(
                                "PIN incorrecto o el teléfono cerró la conexión.",
                                "Incorrect PIN or the phone closed the connection.",
                            )
                            .to_string();
                        break;
                    }
                };

                let (mut tx_cipher, mut rx_cipher) = match hs.finish(&auth_result.payload) {
                    Ok(ch) => ch,
                    Err(_) => {
                        auth_failed = true;
                        last_err = lang
                            .pick(
                                "PIN incorrecto. Verifica el código de 6 dígitos en la app del teléfono.",
                                "Incorrect PIN. Check the 6-digit code in the phone app.",
                            )
                            .to_string();
                        break;
                    }
                };

                // 4. Sesión cifrada AES-256-GCM establecida: enviar configuración inicial cifrada
                let init_msg = ControlMessage::ApplySettings {
                    settings: settings.clone(),
                };
                if let Ok(pkt) = Packet::control(&init_msg, now_micros()) {
                    let _ = pkt.write_encrypted(&mut write_half, &mut tx_cipher).await;
                }

                *telemetry = TelemetrySnapshot::default();
                *decoder = NativeH264Decoder::new().ok();
                *tcp_writer = Some(EncryptedWriter {
                    writer: write_half,
                    cipher: tx_cipher,
                });

                let tx_clone = net_pkt_tx.clone();
                let join = tokio::spawn(async move {
                    loop {
                        match Packet::read_encrypted(&mut read_half, &mut rx_cipher).await {
                            Ok(pkt) => {
                                if tx_clone.send(Ok(pkt)).await.is_err() {
                                    break;
                                }
                            }
                            Err(e) => {
                                let _ = tx_clone.send(Err(e.to_string())).await;
                                break;
                            }
                        }
                    }
                });
                *reader_abort = Some(join.abort_handle());

                let _ = evt_tx.send(BackendEvent::ConnectionChanged(
                    ConnectionState::Connected(label.to_string()),
                ));
                let _ = evt_tx.send(BackendEvent::Log(tr!(
                    lang,
                    "Conectado con cifrado AES-256-GCM a {}",
                    "Connected with AES-256-GCM encryption to {}",
                    label
                )));
                return ConnectOutcome::Connected;
            }
            Ok(Err(e)) => {
                last_err = tr!(
                    lang,
                    "No se pudo conectar a {}: {}",
                    "Could not connect to {}: {}",
                    addr,
                    e
                );
            }
            Err(_) => {
                last_err = tr!(
                    lang,
                    "Tiempo de espera agotado conectando a {}",
                    "Timed out connecting to {}",
                    addr
                );
            }
        }

        if attempt < attempts {
            tokio::time::sleep(Duration::from_millis(350)).await;
        }
    }

    if auth_failed || !silent_on_fail {
        let _ = evt_tx.send(BackendEvent::ConnectionChanged(ConnectionState::Error(
            last_err.clone(),
        )));
        let _ = evt_tx.send(BackendEvent::Log(last_err));
    }
    if auth_failed {
        ConnectOutcome::AuthFailed
    } else {
        ConnectOutcome::Failed
    }
}
