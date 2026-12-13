use crate::i18n::Lang;
#[cfg(target_os = "linux")]
use crate::outputs::{detect_platform_info, DistroFamily};
use crate::tr;
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::cmp::Ordering;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;
#[cfg(target_os = "linux")]
use tokio::process::Command;

pub const GITHUB_REPO: &str = "nyckware/camcraft";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateInstallKind {
    RpmPackage,
    DebPackage,
    StandaloneBinary(PathBuf),
    BrowserOnly,
}

#[derive(Debug, Clone)]
pub struct AvailableUpdate {
    pub version: String,
    pub release_notes: String,
    pub html_url: String,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub asset_size: Option<u64>,
    pub install_kind: UpdateInstallKind,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    body: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

fn parse_semver_core(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let maj = parts.next()?.parse::<u64>().ok()?;
    let min = parts.next()?.parse::<u64>().ok()?;
    let pat = parts.next()?.parse::<u64>().ok()?;
    Some((maj, min, pat))
}

/// Devuelve `true` si `candidate` es estrictamente mayor que `current` según SemVer.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let (Some(cur), Some(cand)) = (parse_semver_core(current), parse_semver_core(candidate)) else {
        return false;
    };
    match cand.cmp(&cur) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => {
            // Una versión estable (0.2.0) es más nueva que una prerelease (0.2.0-beta.1)
            let cur_pre = current.contains('-');
            let cand_pre = candidate.contains('-');
            cur_pre && !cand_pre
        }
    }
}

/// Detecta si el ejecutable actual fue instalado como paquete RPM, DEB o binario suelto.
async fn detect_install_method() -> UpdateInstallKind {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return UpdateInstallKind::BrowserOnly,
    };

    #[cfg(target_os = "linux")]
    {
        let exe_str = exe.to_string_lossy().to_string();
        let in_system_bin = exe_str.starts_with("/usr/bin/") || exe_str.starts_with("/bin/");

        if in_system_bin {
            if let Ok(out) = Command::new("rpm").args(["-qf", &exe_str]).output().await {
                if out.status.success() {
                    return UpdateInstallKind::RpmPackage;
                }
            }
            if let Ok(out) = Command::new("dpkg").args(["-S", &exe_str]).output().await {
                if out.status.success() {
                    return UpdateInstallKind::DebPackage;
                }
            }
        }
    }

    UpdateInstallKind::StandaloneBinary(exe)
}

fn pick_best_asset<'a>(
    assets: &'a [GithubAsset],
    preferred: &UpdateInstallKind,
) -> (Option<&'a GithubAsset>, UpdateInstallKind) {
    #[cfg(target_os = "windows")]
    {
        let arch = std::env::consts::ARCH; // x86_64, aarch64
        let win_exe = assets.iter().find(|a| {
            let name = a.name.to_lowercase();
            name.starts_with("camcraft-pc-")
                && name.contains("windows")
                && name.contains(arch)
                && name.ends_with(".exe")
        });
        if let UpdateInstallKind::StandaloneBinary(exe_path) = preferred {
            if let Some(a) = win_exe {
                return (Some(a), UpdateInstallKind::StandaloneBinary(exe_path.clone()));
            }
        }
        return (None, UpdateInstallKind::BrowserOnly);
    }

    #[cfg(target_os = "linux")]
    {
        let arch_rpm = std::env::consts::ARCH; // x86_64, aarch64
        let arch_deb = match arch_rpm {
            "x86_64" => "amd64",
            "aarch64" => "arm64",
            other => other,
        };

        let rpm_asset = assets
            .iter()
            .find(|a| a.name.ends_with(".rpm") && a.name.contains(arch_rpm));
        let deb_asset = assets
            .iter()
            .find(|a| a.name.ends_with(".deb") && a.name.contains(arch_deb));
        let bin_asset = assets.iter().find(|a| {
            a.name.starts_with("camcraft-pc-")
                && a.name.contains("linux")
                && a.name.contains(arch_rpm)
                && !a.name.ends_with(".rpm")
                && !a.name.ends_with(".deb")
        });

        match preferred {
            UpdateInstallKind::RpmPackage => {
                if let Some(a) = rpm_asset {
                    return (Some(a), UpdateInstallKind::RpmPackage);
                }
            }
            UpdateInstallKind::DebPackage => {
                if let Some(a) = deb_asset {
                    return (Some(a), UpdateInstallKind::DebPackage);
                }
            }
            UpdateInstallKind::StandaloneBinary(exe_path) => {
                if let Some(a) = bin_asset {
                    return (Some(a), UpdateInstallKind::StandaloneBinary(exe_path.clone()));
                }
                // Respaldo: si el release solo subió .rpm/.deb, ofrecer el paquete de la distro
                match detect_platform_info().family {
                    DistroFamily::Fedora | DistroFamily::OpenSuse => {
                        if let Some(a) = rpm_asset {
                            return (Some(a), UpdateInstallKind::RpmPackage);
                        }
                    }
                    DistroFamily::DebianUbuntu => {
                        if let Some(a) = deb_asset {
                            return (Some(a), UpdateInstallKind::DebPackage);
                        }
                    }
                    _ => {}
                }
            }
            UpdateInstallKind::BrowserOnly => {}
        }

        (None, UpdateInstallKind::BrowserOnly)
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (assets, preferred);
        (None, UpdateInstallKind::BrowserOnly)
    }
}

fn build_http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(format!("CamCraft/{CURRENT_VERSION}"))
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .context("Failed to initialize HTTP client")
}

/// Consulta `releases/latest` en GitHub. Devuelve `Ok(Some(update))` si existe una versión superior.
pub async fn check_for_updates(lang: Lang) -> Result<Option<AvailableUpdate>> {
    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let client = build_http_client()?;
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context(lang.pick(
            "No se pudo conectar con GitHub para comprobar actualizaciones",
            "Could not reach GitHub to check for updates",
        ))?;

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        // Todavía no hay ningún Release publicado en el repositorio
        return Ok(None);
    }
    if !resp.status().is_success() {
        bail!(tr!(
            lang,
            "GitHub respondió con estado HTTP {}",
            "GitHub responded with HTTP status {}",
            resp.status()
        ));
    }

    let release: GithubRelease = resp.json().await.context(lang.pick(
        "No se pudo interpretar la respuesta de GitHub Releases",
        "Could not parse GitHub Releases response",
    ))?;

    if release.draft || release.prerelease {
        return Ok(None);
    }

    let clean_ver = release.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    if !is_newer_version(CURRENT_VERSION, &clean_ver) {
        return Ok(None);
    }

    let preferred = detect_install_method().await;
    let (asset, install_kind) = pick_best_asset(&release.assets, &preferred);

    Ok(Some(AvailableUpdate {
        version: clean_ver,
        release_notes: release.body.trim().to_string(),
        html_url: release.html_url,
        asset_name: asset.map(|a| a.name.clone()),
        asset_url: asset.map(|a| a.browser_download_url.clone()),
        asset_size: asset.map(|a| a.size),
        install_kind,
    }))
}

/// Descarga el artefacto del release e instala la actualización según el método detectado.
pub async fn download_and_install_update<F>(
    update: &AvailableUpdate,
    lang: Lang,
    mut on_progress: F,
) -> Result<String>
where
    F: FnMut(f32, String),
{
    let Some(download_url) = update.asset_url.as_deref() else {
        open_url_in_browser(&update.html_url);
        return Ok(lang
            .pick(
                "No se encontró un paquete compatible; se abrió la página de descarga en el navegador.",
                "No matching package was found; opened the download page in your browser.",
            )
            .to_string());
    };

    let filename = update
        .asset_name
        .as_deref()
        .unwrap_or("camcraft-update.bin");

    on_progress(
        0.02,
        tr!(lang, "Descargando {}...", "Downloading {}...", filename),
    );

    let client = reqwest::Client::builder()
        .user_agent(format!("CamCraft/{CURRENT_VERSION}"))
        .build()
        .context("HTTP client error")?;

    let mut resp = client
        .get(download_url)
        .send()
        .await
        .context(lang.pick("Error al iniciar la descarga", "Failed to start download"))?;

    if !resp.status().is_success() {
        bail!(tr!(
            lang,
            "Error descargando actualización (HTTP {})",
            "Failed downloading update (HTTP {})",
            resp.status()
        ));
    }

    let total = resp.content_length().or(update.asset_size).unwrap_or(0);
    let tmp_path = std::env::temp_dir().join(format!("camcraft-update-{filename}"));
    let mut file = tokio::fs::File::create(&tmp_path)
        .await
        .context("Could not create temp download file")?;

    let mut downloaded: u64 = 0;
    while let Some(chunk) = resp.chunk().await? {
        file.write_all(&chunk).await?;
        downloaded += chunk.len() as u64;
        let frac = if total > 0 {
            (downloaded as f32 / total as f32).clamp(0.0, 0.92)
        } else {
            0.5
        };
        let mb_done = downloaded as f64 / (1024.0 * 1024.0);
        let msg = if total > 0 {
            let mb_total = total as f64 / (1024.0 * 1024.0);
            tr!(
                lang,
                "Descargando {} ({:.1} / {:.1} MB)...",
                "Downloading {} ({:.1} / {:.1} MB)...",
                filename,
                mb_done,
                mb_total
            )
        } else {
            tr!(
                lang,
                "Descargando {} ({:.1} MB)...",
                "Downloading {} ({:.1} MB)...",
                filename,
                mb_done
            )
        };
        on_progress(frac, msg);
    }
    file.flush().await?;
    drop(file);

    on_progress(
        0.95,
        lang.pick("Instalando actualización...", "Installing update...")
            .to_string(),
    );

    let result_msg = match &update.install_kind {
        UpdateInstallKind::RpmPackage => {
            install_rpm_with_pkexec(&tmp_path, lang).await?;
            let _ = fs::remove_file(&tmp_path);
            tr!(
                lang,
                "CamCraft v{} instalado vía RPM. Reinicia la aplicación para usar la nueva versión.",
                "CamCraft v{} installed via RPM. Restart the application to use the new version.",
                update.version
            )
        }
        UpdateInstallKind::DebPackage => {
            install_deb_with_pkexec(&tmp_path, lang).await?;
            let _ = fs::remove_file(&tmp_path);
            tr!(
                lang,
                "CamCraft v{} instalado vía DEB. Reinicia la aplicación para usar la nueva versión.",
                "CamCraft v{} installed via DEB. Restart the application to use the new version.",
                update.version
            )
        }
        UpdateInstallKind::StandaloneBinary(target_exe) => {
            replace_standalone_binary(&tmp_path, target_exe, lang)?;
            tr!(
                lang,
                "Binario actualizado a v{}. Reinicia CamCraft para aplicar los cambios.",
                "Binary updated to v{}. Restart CamCraft to apply changes.",
                update.version
            )
        }
        UpdateInstallKind::BrowserOnly => {
            open_url_in_browser(&update.html_url);
            lang.pick(
                "Página de descarga abierta en el navegador.",
                "Download page opened in your browser.",
            )
            .to_string()
        }
    };

    on_progress(1.0, result_msg.clone());
    Ok(result_msg)
}

#[cfg(target_os = "linux")]
async fn install_rpm_with_pkexec(rpm_path: &Path, lang: Lang) -> Result<()> {
    let path_str = rpm_path.to_string_lossy().to_string();
    let distro = detect_platform_info().family;
    let output = match distro {
        DistroFamily::Fedora => {
            Command::new("pkexec")
                .args(["dnf", "upgrade", "-y", &path_str])
                .output()
                .await
        }
        DistroFamily::OpenSuse => {
            Command::new("pkexec")
                .args(["zypper", "--non-interactive", "install", "--allow-unsigned-rpm", &path_str])
                .output()
                .await
        }
        _ => {
            Command::new("pkexec")
                .args(["rpm", "-Uvh", &path_str])
                .output()
                .await
        }
    }
    .context(lang.pick(
        "No se pudo ejecutar 'pkexec' para instalar el paquete RPM",
        "Could not run 'pkexec' to install the RPM package",
    ))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(tr!(
            lang,
            "Fallo instalando el paquete RPM: {}",
            "Failed installing RPM package: {}",
            stderr.trim()
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
async fn install_rpm_with_pkexec(_rpm_path: &Path, _lang: Lang) -> Result<()> {
    bail!("RPM installation is only supported on Linux")
}

#[cfg(target_os = "linux")]
async fn install_deb_with_pkexec(deb_path: &Path, lang: Lang) -> Result<()> {
    let path_str = deb_path.to_string_lossy().to_string();
    let output = Command::new("pkexec")
        .args(["apt-get", "install", "-y", &path_str])
        .output()
        .await
        .context(lang.pick(
            "No se pudo ejecutar 'pkexec' para instalar el paquete DEB",
            "Could not run 'pkexec' to install the DEB package",
        ))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(tr!(
            lang,
            "Fallo instalando el paquete DEB: {}",
            "Failed installing DEB package: {}",
            stderr.trim()
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
async fn install_deb_with_pkexec(_deb_path: &Path, _lang: Lang) -> Result<()> {
    bail!("DEB installation is only supported on Linux")
}

fn replace_standalone_binary(downloaded: &Path, target_exe: &Path, lang: Lang) -> Result<()> {
    let staged = target_exe.with_extension("new");
    fs::copy(downloaded, &staged).context(lang.pick(
        "No se pudo escribir el nuevo binario junto al ejecutable actual (verifica permisos)",
        "Could not write the new binary next to the current executable (check permissions)",
    ))?;
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&staged)?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&staged, perms)?;
    }
    #[cfg(target_os = "windows")]
    {
        // En Windows no se puede sobrescribir un .exe en ejecución, pero sí renombrarlo
        let old_exe = target_exe.with_extension("old");
        let _ = fs::remove_file(&old_exe);
        fs::rename(target_exe, &old_exe).context(lang.pick(
            "No se pudo apartar el ejecutable actual en Windows",
            "Could not move the running Windows executable aside",
        ))?;
    }
    fs::rename(&staged, target_exe).context(lang.pick(
        "No se pudo reemplazar el ejecutable actual",
        "Could not replace the current executable",
    ))?;
    let _ = fs::remove_file(downloaded);
    Ok(())
}

pub fn open_url_in_browser(url: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

/// Relanza el binario actual y solicita cerrar la instancia actual.
pub fn restart_current_app() -> Result<()> {
    let exe = std::env::current_exe().context("current_exe unavailable")?;
    std::process::Command::new(exe).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_works() {
        assert!(is_newer_version("0.1.0", "0.1.1"));
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.9.9", "1.0.0"));
        assert!(is_newer_version("0.2.0-beta.1", "0.2.0"));
        assert!(!is_newer_version("0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
        assert!(!is_newer_version("0.2.0", "0.2.0-rc.1"));
    }
}
