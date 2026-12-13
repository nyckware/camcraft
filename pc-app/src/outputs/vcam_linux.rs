use crate::i18n::Lang;
use crate::outputs::{VirtualCamera, VirtualDeviceInfo};
use crate::tr;
use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

const V4L2_BUF_TYPE_VIDEO_OUTPUT: u32 = 2;
const V4L2_FIELD_NONE: u32 = 1;
const V4L2_COLORSPACE_SRGB: u32 = 8;
const V4L2_PIX_FMT_YUYV: u32 = u32::from_le_bytes(*b"YUYV");

pub const CAMCRAFT_VIDEO_NR: u32 = 10;
pub const CAMCRAFT_CARD_LABEL: &str = "CamCraft Camera";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DistroFamily {
    Fedora,
    DebianUbuntu,
    Arch,
    OpenSuse,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct DistroDetection {
    pub pretty_name: String,
    pub kernel_release: String,
    pub family: DistroFamily,
    pub install_script: Option<String>,
}

impl DistroDetection {
    pub fn packages_summary(&self, lang: Lang) -> &'static str {
        match self.family {
            DistroFamily::Fedora => lang.pick(
                "Repositorio RPM Fusion Free (si falta), akmod-v4l2loopback y kernel-devel (compilado con akmods)",
                "RPM Fusion Free repository (if missing), akmod-v4l2loopback, and kernel-devel (built with akmods)",
            ),
            DistroFamily::DebianUbuntu => lang.pick(
                "v4l2loopback-dkms y linux-headers para el kernel actual (vía apt-get)",
                "v4l2loopback-dkms and linux-headers for the running kernel (via apt-get)",
            ),
            DistroFamily::Arch => lang.pick(
                "v4l2loopback-dkms (vía pacman)",
                "v4l2loopback-dkms (via pacman)",
            ),
            DistroFamily::OpenSuse => lang.pick(
                "v4l2loopback-kmp-default (vía zypper)",
                "v4l2loopback-kmp-default (via zypper)",
            ),
            DistroFamily::Unknown => lang.pick(
                "Distribución no reconocida automáticamente (instala v4l2loopback manualmente)",
                "Distribution not recognized automatically (install v4l2loopback manually)",
            ),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2PixFormat {
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    sizeimage: u32,
    colorspace: u32,
    priv_: u32,
    flags: u32,
    ycbcr_enc: u32,
    quantization: u32,
    xfer_func: u32,
}

#[repr(C)]
union V4l2FormatUnion {
    pix: V4l2PixFormat,
    raw_data: [u8; 200],
    _align: *mut libc::c_void,
}

#[repr(C)]
struct V4l2Format {
    type_: u32,
    fmt: V4l2FormatUnion,
}

const fn vidioc_s_fmt() -> u64 {
    let dir_read_write: u64 = 3;
    let size = std::mem::size_of::<V4l2Format>() as u64;
    let type_v = b'V' as u64;
    let nr: u64 = 5;
    (dir_read_write << 30) | (size << 16) | (type_v << 8) | nr
}

fn resolve_sbin_tool(name: &'static str) -> String {
    let usr_sbin = format!("/usr/sbin/{name}");
    if Path::new(&usr_sbin).exists() {
        return usr_sbin;
    }
    let sbin = format!("/sbin/{name}");
    if Path::new(&sbin).exists() {
        return sbin;
    }
    name.to_string()
}

fn running_kernel_release() -> String {
    fs::read_to_string("/proc/sys/kernel/osrelease")
        .unwrap_or_else(|_| "desconocido".to_string())
        .trim()
        .to_string()
}

/// Comprueba sin permisos de administrador si el módulo `v4l2loopback` existe para el kernel actual.
pub async fn is_v4l2loopback_module_installed() -> bool {
    let modinfo = resolve_sbin_tool("modinfo");
    if let Ok(out) = Command::new(&modinfo).arg("v4l2loopback").output().await {
        if out.status.success() {
            return true;
        }
    }

    // Respaldo: buscar en modules.dep del kernel en ejecución
    let kver = running_kernel_release();
    let dep_path = format!("/lib/modules/{kver}/modules.dep");
    if let Ok(content) = fs::read_to_string(dep_path) {
        if content.contains("v4l2loopback") {
            return true;
        }
    }
    false
}

/// Detecta la distribución Linux leyendo `/etc/os-release` y genera el plan de instalación adecuado.
pub fn detect_linux_distro() -> DistroDetection {
    let kernel_release = running_kernel_release();
    let os_release_raw = fs::read_to_string("/etc/os-release").unwrap_or_default();
    let mut fields = HashMap::new();

    for line in os_release_raw.lines() {
        if let Some((k, v)) = line.split_once('=') {
            let clean = v.trim().trim_matches('"').trim_matches('\'').to_string();
            fields.insert(k.trim().to_uppercase(), clean);
        }
    }

    let id = fields.get("ID").cloned().unwrap_or_default().to_lowercase();
    let id_like = fields
        .get("ID_LIKE")
        .cloned()
        .unwrap_or_default()
        .to_lowercase();
    let pretty_name = fields
        .get("PRETTY_NAME")
        .cloned()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if id.is_empty() {
                "Linux".to_string()
            } else {
                id.clone()
            }
        });

    let family = if id == "fedora" || id_like.contains("fedora") {
        DistroFamily::Fedora
    } else if id == "debian"
        || id == "ubuntu"
        || id_like.contains("debian")
        || id_like.contains("ubuntu")
    {
        DistroFamily::DebianUbuntu
    } else if id == "arch" || id_like.contains("arch") {
        DistroFamily::Arch
    } else if id.contains("suse") || id_like.contains("suse") {
        DistroFamily::OpenSuse
    } else {
        DistroFamily::Unknown
    };

    let install_script = match family {
        DistroFamily::Fedora => Some(
            "echo '[CamCraft] Checking RPM Fusion Free repository...'; \
             FEDVER=$(rpm -E %fedora); \
             if ! rpm -q rpmfusion-free-release >/dev/null 2>&1; then \
                 dnf install -y \"https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-${FEDVER}.noarch.rpm\" \
                 || dnf install -y https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-rawhide.noarch.rpm; \
             fi; \
             echo '[CamCraft] Installing akmod-v4l2loopback and kernel headers...'; \
             dnf install -y akmod-v4l2loopback \"kernel-devel-uname-r == $(uname -r)\" \
             || dnf install -y akmod-v4l2loopback kernel-devel; \
             echo '[CamCraft] Building v4l2loopback module with akmods...'; \
             akmods --force --kernels \"$(uname -r)\"; \
             depmod -a"
                .to_string(),
        ),
        DistroFamily::DebianUbuntu => Some(
            "export DEBIAN_FRONTEND=noninteractive; \
             echo '[CamCraft] Updating APT package lists...'; \
             apt-get update; \
             echo '[CamCraft] Installing v4l2loopback-dkms and kernel headers...'; \
             apt-get install -y v4l2loopback-dkms \"linux-headers-$(uname -r)\" || apt-get install -y v4l2loopback-dkms; \
             depmod -a"
                .to_string(),
        ),
        DistroFamily::Arch => Some(
            "echo '[CamCraft] Installing v4l2loopback-dkms with pacman...'; \
             pacman -Sy --noconfirm --needed v4l2loopback-dkms; \
             depmod -a"
                .to_string(),
        ),
        DistroFamily::OpenSuse => Some(
            "echo '[CamCraft] Installing v4l2loopback-kmp-default with zypper...'; \
             zypper --non-interactive install v4l2loopback-kmp-default; \
             depmod -a"
                .to_string(),
        ),
        DistroFamily::Unknown => None,
    };

    DistroDetection {
        pretty_name,
        kernel_release,
        family,
        install_script,
    }
}

/// Verifica si ya existe un dispositivo `v4l2loopback` de CamCraft cargado en el sistema.
pub fn has_camcraft_v4l2_device(devices: &[VirtualDeviceInfo]) -> bool {
    devices
        .iter()
        .any(|d| d.name.to_lowercase().contains("camcraft"))
}

/// Verifica si la configuración permanente de arranque (`/etc/modules-load.d/camcraft.conf`) ya está instalada.
pub fn is_permanent_vcam_installed() -> bool {
    Path::new("/etc/modules-load.d/camcraft.conf").exists()
        && Path::new("/etc/modprobe.d/camcraft.conf").exists()
}

fn build_load_and_persist_snippet(permanent: bool) -> String {
    let modprobe = resolve_sbin_tool("modprobe");
    if permanent {
        format!(
            "echo '[CamCraft] Guardando configuración de arranque permanente...'; \
             printf 'v4l2loopback\\n' > /etc/modules-load.d/camcraft.conf; \
             printf 'options v4l2loopback video_nr={nr} card_label=\"{label}\" exclusive_caps=1\\n' > /etc/modprobe.d/camcraft.conf; \
             echo '[CamCraft] Cargando módulo v4l2loopback en el kernel...'; \
             {mp} v4l2loopback video_nr={nr} card_label=\"{label}\" exclusive_caps=1",
            nr = CAMCRAFT_VIDEO_NR,
            label = CAMCRAFT_CARD_LABEL,
            mp = modprobe,
        )
    } else {
        format!(
            "echo '[CamCraft] Cargando módulo v4l2loopback para la sesión actual...'; \
             {mp} v4l2loopback video_nr={nr} card_label=\"{label}\" exclusive_caps=1",
            nr = CAMCRAFT_VIDEO_NR,
            label = CAMCRAFT_CARD_LABEL,
            mp = modprobe,
        )
    }
}

/// Ejecuta un script privilegiado con `pkexec /bin/sh -c` reportando su salida línea por línea en vivo.
async fn run_pkexec_script_streaming<F>(script: &str, lang: Lang, mut on_line: F) -> Result<()>
where
    F: FnMut(String),
{
    let full_script = format!("set -e; {script}");
    let mut child = Command::new("pkexec")
        .args(["/bin/sh", "-c", &full_script])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context(lang.pick(
            "No se pudo ejecutar 'pkexec' para solicitar autorización del sistema",
            "Could not run 'pkexec' to request system authorization",
        ))?;

    let stdout = child.stdout.take().context("stdout not available")?;
    let stderr = child.stderr.take().context("stderr not available")?;

    let mut out_lines = BufReader::new(stdout).lines();
    let mut err_lines = BufReader::new(stderr).lines();
    let mut last_err_lines: Vec<String> = Vec::new();
    let mut out_done = false;
    let mut err_done = false;

    while !out_done || !err_done {
        tokio::select! {
            res = out_lines.next_line(), if !out_done => {
                match res {
                    Ok(Some(line)) => {
                        let trimmed = line.trim().to_string();
                        if !trimmed.is_empty() {
                            on_line(trimmed);
                        }
                    }
                    _ => out_done = true,
                }
            }
            res = err_lines.next_line(), if !err_done => {
                match res {
                    Ok(Some(line)) => {
                        let trimmed = line.trim().to_string();
                        if !trimmed.is_empty() {
                            if last_err_lines.len() >= 6 {
                                last_err_lines.remove(0);
                            }
                            last_err_lines.push(trimmed.clone());
                            on_line(trimmed);
                        }
                    }
                    _ => err_done = true,
                }
            }
        }
    }

    let status = child.wait().await?;
    if !status.success() {
        let joined_err = last_err_lines.join(" | ");
        if joined_err.contains("Key was rejected by service")
            || joined_err.contains("Required key not available")
        {
            bail!(tr!(
                lang,
                "El paquete se instaló, pero UEFI Secure Boot bloqueó la carga del módulo sin firmar ({}). Desactiva Secure Boot en BIOS o firma la clave de akmods con mokutil.",
                "The package was installed, but UEFI Secure Boot blocked loading the unsigned module ({}). Disable Secure Boot in BIOS or enroll the akmods key with mokutil.",
                joined_err
            ));
        }
        let fallback_err = lang.pick(
            "Autorización cancelada o error en el comando.",
            "Authorization cancelled or command failed.",
        );
        bail!(tr!(
            lang,
            "La operación finalizó con código {:?}: {}",
            "Operation exited with code {:?}: {}",
            status.code(),
            if joined_err.is_empty() { fallback_err } else { &joined_err }
        ));
    }

    Ok(())
}

/// Activa (y opcionalmente instala en el sistema operativo si `install_missing_package` es `true`)
/// el módulo `v4l2loopback` en una única autorización `pkexec`.
pub async fn setup_or_install_vcam<F>(
    install_missing_package: bool,
    permanent: bool,
    distro: &DistroDetection,
    lang: Lang,
    on_line: F,
) -> Result<()>
where
    F: FnMut(String),
{
    let load_snippet = build_load_and_persist_snippet(permanent);
    let combined_script = if install_missing_package {
        let Some(pkg_script) = &distro.install_script else {
            bail!(tr!(
                lang,
                "No hay receta automática para '{}'. Instala el paquete v4l2loopback con el gestor de tu distribución.",
                "No automatic recipe for '{}'. Install the v4l2loopback package using your distro's package manager.",
                distro.pretty_name
            ));
        };
        format!("{pkg_script}; {load_snippet}")
    } else {
        load_snippet
    };

    run_pkexec_script_streaming(&combined_script, lang, on_line).await
}

/// Escanea `/sys/class/video4linux` para listar dispositivos V4L2 disponibles,
/// priorizando los creados por `v4l2loopback` (ej. "CamCraft Camera").
pub fn discover_v4l2_devices() -> Vec<VirtualDeviceInfo> {
    let mut devices = Vec::new();
    let sys_dir = Path::new("/sys/class/video4linux");
    let Ok(entries) = fs::read_dir(sys_dir) else {
        return devices;
    };

    for entry in entries.flatten() {
        let dev_name = entry.file_name().to_string_lossy().to_string();
        let name_file = entry.path().join("name");
        let friendly = fs::read_to_string(&name_file)
            .unwrap_or_else(|_| "Dispositivo V4L2".to_string())
            .trim()
            .to_string();
        let dev_path = format!("/dev/{dev_name}");
        if Path::new(&dev_path).exists() {
            devices.push(VirtualDeviceInfo {
                path: dev_path,
                name: friendly,
            });
        }
    }

    devices.sort_by(|a, b| {
        let a_camcraft = a.name.to_lowercase().contains("camcraft");
        let b_camcraft = b.name.to_lowercase().contains("camcraft");
        b_camcraft.cmp(&a_camcraft).then_with(|| a.path.cmp(&b.path))
    });
    devices
}

pub struct LinuxV4l2Camera {
    path: String,
    file: File,
    configured_dims: Option<(usize, usize)>,
}

impl LinuxV4l2Camera {
    pub fn open(path: &str) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .with_context(|| format!("No se pudo abrir {path} con permisos de lectura/escritura"))?;

        Ok(Self {
            path: path.to_string(),
            file,
            configured_dims: None,
        })
    }
}

impl VirtualCamera for LinuxV4l2Camera {
    fn device_path(&self) -> &str {
        &self.path
    }

    fn configure(&mut self, width: usize, height: usize) -> Result<()> {
        if self.configured_dims == Some((width, height)) {
            return Ok(());
        }

        let bytesperline = (width * 2) as u32;
        let sizeimage = bytesperline * (height as u32);

        let mut vfmt = V4l2Format {
            type_: V4L2_BUF_TYPE_VIDEO_OUTPUT,
            fmt: V4l2FormatUnion {
                pix: V4l2PixFormat {
                    width: width as u32,
                    height: height as u32,
                    pixelformat: V4L2_PIX_FMT_YUYV,
                    field: V4L2_FIELD_NONE,
                    bytesperline,
                    sizeimage,
                    colorspace: V4L2_COLORSPACE_SRGB,
                    priv_: 0,
                    flags: 0,
                    ycbcr_enc: 0,
                    quantization: 0,
                    xfer_func: 0,
                },
            },
        };

        let ret = unsafe { libc::ioctl(self.file.as_raw_fd(), vidioc_s_fmt() as _, &mut vfmt) };
        if ret < 0 {
            let err = std::io::Error::last_os_error();
            bail!(
                "VIDIOC_S_FMT falló en {} ({}x{} YUYV): {} — verifica que sea un dispositivo v4l2loopback",
                self.path,
                width,
                height,
                err
            );
        }

        self.configured_dims = Some((width, height));
        Ok(())
    }

    fn write_yuyv_frame(&mut self, yuyv: &[u8]) -> Result<()> {
        self.file
            .write_all(yuyv)
            .with_context(|| format!("Error escribiendo frame YUYV en {}", self.path))?;
        Ok(())
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;

    #[test]
    fn v4l2_format_struct_size_matches_kernel_abi() {
        assert_eq!(std::mem::size_of::<V4l2Format>(), 208);
    }
}
