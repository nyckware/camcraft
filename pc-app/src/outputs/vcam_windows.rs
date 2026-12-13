use crate::i18n::Lang;
use crate::outputs::{DistroDetection, DistroFamily, VirtualCamera, VirtualDeviceInfo};
use anyhow::{bail, Context, Result};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::process::Command;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CLASSES_ROOT, KEY_READ,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

const SHM_NAME: &str = "Local\\CamCraftVcamFrame_v1";
const MUTEX_NAME: &str = "Local\\CamCraftVcamMutex_v1";
const CLSID_REG_SUBKEY: &str = "CLSID\\{C4A3C2A1-7B8E-4F90-9A1B-C4A3C2A10001}";
const SHM_MAGIC: u32 = 0x4343_5643; // "CCVC"
const SHM_VERSION: u32 = 1;
const SHM_MAX_PAYLOAD: usize = 8 * 1024 * 1024; // 8 MiB
const SHM_HEADER_LEN: usize = 64;

#[repr(C, packed)]
struct SharedFrameHeader {
    magic: u32,
    version: u32,
    width: u32,
    height: u32,
    stride: u32,
    format: u32, // 1 = YUY2
    frame_seq: u64,
    timestamp_us: u64,
    max_payload: u32,
    data_len: u32,
    reserved: [u8; 16],
}

const _: () = assert!(std::mem::size_of::<SharedFrameHeader>() == SHM_HEADER_LEN);

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn is_directshow_filter_registered() -> bool {
    let subkey = to_wide(CLSID_REG_SUBKEY);
    let mut hkey: HKEY = ptr::null_mut();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CLASSES_ROOT,
            subkey.as_ptr(),
            0,
            KEY_READ,
            &mut hkey,
        )
    };
    if status == ERROR_SUCCESS {
        unsafe {
            RegCloseKey(hkey);
        }
        true
    } else {
        false
    }
}

fn find_vcam_dll_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let beside = dir.join("camcraft-vcam.dll");
    if beside.is_file() {
        return Some(beside);
    }
    None
}

pub fn detect_windows_info() -> DistroDetection {
    DistroDetection {
        pretty_name: "Windows".to_string(),
        kernel_release: std::env::consts::ARCH.to_string(),
        family: DistroFamily::Windows,
        install_script: Some("regsvr32 /s camcraft-vcam.dll".to_string()),
    }
}

pub fn discover_vcam_devices() -> Vec<VirtualDeviceInfo> {
    if is_directshow_filter_registered() {
        vec![VirtualDeviceInfo {
            path: "camcraft-dshow".to_string(),
            name: "CamCraft Camera (DirectShow)".to_string(),
        }]
    } else {
        Vec::new()
    }
}

pub fn has_camcraft_vcam(devices: &[VirtualDeviceInfo]) -> bool {
    !devices.is_empty()
}

pub async fn is_vcam_module_installed() -> bool {
    is_directshow_filter_registered()
}

pub fn is_permanent_vcam_installed() -> bool {
    is_directshow_filter_registered()
}

pub struct WindowsShmCamera {
    map_handle: HANDLE,
    mutex_handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    width: usize,
    height: usize,
    seq: u64,
}

unsafe impl Send for WindowsShmCamera {}

impl WindowsShmCamera {
    pub fn open() -> Result<Self> {
        let total_size = SHM_HEADER_LEN + SHM_MAX_PAYLOAD;
        let shm_w = to_wide(SHM_NAME);
        let mutex_w = to_wide(MUTEX_NAME);

        let map_handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                ptr::null(),
                PAGE_READWRITE,
                0,
                total_size as u32,
                shm_w.as_ptr(),
            )
        };
        if map_handle.is_null() {
            bail!("CreateFileMappingW falló al crear memoria compartida para CamCraft Camera");
        }

        let view = unsafe { MapViewOfFile(map_handle, FILE_MAP_ALL_ACCESS, 0, 0, total_size) };
        if view.Value.is_null() {
            unsafe { CloseHandle(map_handle) };
            bail!("MapViewOfFile falló al mapear memoria compartida de CamCraft Camera");
        }

        let mutex_handle = unsafe { CreateMutexW(ptr::null(), 0, mutex_w.as_ptr()) };
        if mutex_handle.is_null() {
            unsafe {
                UnmapViewOfFile(view);
                CloseHandle(map_handle);
            }
            bail!("CreateMutexW falló al crear mutex de CamCraft Camera");
        }

        Ok(Self {
            map_handle,
            mutex_handle,
            view,
            width: 0,
            height: 0,
            seq: 0,
        })
    }
}

impl Drop for WindowsShmCamera {
    fn drop(&mut self) {
        unsafe {
            if !self.view.Value.is_null() {
                UnmapViewOfFile(self.view);
            }
            if !self.map_handle.is_null() {
                CloseHandle(self.map_handle);
            }
            if !self.mutex_handle.is_null() {
                CloseHandle(self.mutex_handle);
            }
        }
    }
}

impl VirtualCamera for WindowsShmCamera {
    fn device_path(&self) -> &str {
        "camcraft-dshow"
    }

    fn configure(&mut self, width: usize, height: usize) -> Result<()> {
        self.width = width;
        self.height = height;
        Ok(())
    }

    fn write_yuyv_frame(&mut self, yuyv: &[u8]) -> Result<()> {
        if self.width == 0 || self.height == 0 || yuyv.len() > SHM_MAX_PAYLOAD {
            return Ok(());
        }
        let wait = unsafe { WaitForSingleObject(self.mutex_handle, 16) };
        if wait != WAIT_OBJECT_0 {
            return Ok(());
        }

        self.seq = self.seq.wrapping_add(1);
        let ts_us = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros() as u64;

        let hdr = SharedFrameHeader {
            magic: SHM_MAGIC,
            version: SHM_VERSION,
            width: self.width as u32,
            height: self.height as u32,
            stride: (self.width * 2) as u32,
            format: 1, // YUY2
            frame_seq: self.seq,
            timestamp_us: ts_us,
            max_payload: SHM_MAX_PAYLOAD as u32,
            data_len: yuyv.len() as u32,
            reserved: [0u8; 16],
        };

        unsafe {
            let base = self.view.Value as *mut u8;
            ptr::write_unaligned(base as *mut SharedFrameHeader, hdr);
            ptr::copy_nonoverlapping(yuyv.as_ptr(), base.add(SHM_HEADER_LEN), yuyv.len());
            ReleaseMutex(self.mutex_handle);
        }
        Ok(())
    }
}

pub fn open_virtual_camera(_path: &str) -> Result<Box<dyn VirtualCamera>> {
    Ok(Box::new(WindowsShmCamera::open()?))
}

pub async fn setup_or_install_vcam<F>(
    _install_missing_package: bool,
    _permanent: bool,
    _distro: &DistroDetection,
    lang: Lang,
    mut on_progress: F,
) -> Result<()>
where
    F: FnMut(String),
{
    let Some(dll_path) = find_vcam_dll_path() else {
        bail!(lang.pick(
            "No se encontró 'camcraft-vcam.dll' junto a camcraft-pc.exe. Descarga el paquete ZIP completo de Windows.",
            "Could not find 'camcraft-vcam.dll' next to camcraft-pc.exe. Download the full Windows ZIP package.",
        ));
    };

    on_progress(
        lang.pick(
            "Registrando CamCraft Camera (DirectShow) con permisos de administrador...",
            "Registering CamCraft Camera (DirectShow) with administrator privileges...",
        )
        .to_string(),
    );

    let dll_str = dll_path.to_string_lossy().replace('\'', "''");
    let ps_cmd = format!(
        "Start-Process -FilePath 'regsvr32.exe' -ArgumentList '/s','\"{dll_str}\"' -Verb RunAs -Wait"
    );

    let status = Command::new("powershell")
        .args(["-NoProfile", "-Command", &ps_cmd])
        .status()
        .await
        .context(lang.pick(
            "No se pudo ejecutar PowerShell para registrar camcraft-vcam.dll",
            "Could not run PowerShell to register camcraft-vcam.dll",
        ))?;

    if !status.success() || !is_directshow_filter_registered() {
        bail!(lang.pick(
            "No se completó el registro de camcraft-vcam.dll (cancelado o permisos insuficientes).",
            "camcraft-vcam.dll registration did not complete (canceled or insufficient privileges).",
        ));
    }

    Ok(())
}
