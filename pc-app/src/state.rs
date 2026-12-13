use crate::i18n::Lang;
use crate::outputs::vcam_linux::DistroDetection;
use crate::outputs::VirtualDeviceInfo;
use crate::protocol::{CameraInfo, StreamSettings};
use crate::transport::adb::AdbDevice;
use crate::transport::mdns::WifiDevice;
use crate::updater::AvailableUpdate;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionMode {
    UsbAdb,
    Wifi,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    Disconnected,
    Connecting(String),
    Connected(String),
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VcamSetupMode {
    SessionOnly,
    PermanentOnBoot,
}

#[derive(Debug, Clone, Default)]
pub struct TelemetrySnapshot {
    pub device_model: Option<String>,
    pub battery_percent: Option<u8>,
    pub charging: bool,
    pub device_temp_c: Option<f32>,
    pub actual_fps: f32,
    pub video_bitrate_kbps: u32,
    pub rtt_ms: Option<f32>,
    pub received_video_packets: u64,
    pub received_audio_packets: u64,
    pub audio_peak_level: f32,
}

#[derive(Debug, Clone)]
pub struct PreviewFrame {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
pub enum UiCommand {
    RefreshSystemDevices,
    SetLanguage(Lang),
    SetupVirtualCamera {
        mode: VcamSetupMode,
        install_missing_package: bool,
    },
    ConnectUsb {
        serial: Option<String>,
        port: u16,
        pin: String,
        auto_launch_app: bool,
    },
    ConnectWifi {
        host: String,
        port: u16,
        pin: String,
    },
    Disconnect,
    UpdateSettings(StreamSettings),
    TriggerAutofocus,
    RequestKeyframe,
    SetLocalAudioGain {
        gain: f32,
        muted: bool,
    },
    SetAutoReconnect(bool),
    SelectVirtualCamera {
        device_path: Option<String>,
    },
    SetTestPattern(bool),
    CheckForUpdates {
        manual: bool,
    },
    InstallUpdate(AvailableUpdate),
}

#[derive(Debug, Clone)]
pub enum BackendEvent {
    ConnectionChanged(ConnectionState),
    AdbDevicesUpdated(Vec<AdbDevice>),
    WifiDevicesUpdated(Vec<WifiDevice>),
    VirtualCamerasUpdated {
        devices: Vec<VirtualDeviceInfo>,
        camcraft_vcam_present: bool,
        module_installed: bool,
        permanent_installed: bool,
        distro: DistroDetection,
    },
    PromptVirtualCameraSetup,
    VirtualCameraSetupProgress(String),
    VirtualCameraSetupFinished {
        success: bool,
        message: String,
    },
    VirtualMicStatus(bool),
    DeviceCapabilities {
        device_model: String,
        cameras: Vec<CameraInfo>,
    },
    SettingsSyncedFromDevice(StreamSettings),
    TelemetryUpdated(TelemetrySnapshot),
    UpdateCheckFinished {
        manual: bool,
        result: Result<Option<AvailableUpdate>, String>,
    },
    UpdateInstallProgress {
        progress: f32,
        status: String,
    },
    UpdateInstallFinished {
        success: bool,
        message: String,
    },
    Log(String),
}
