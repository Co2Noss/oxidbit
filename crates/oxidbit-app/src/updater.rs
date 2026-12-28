//! GitHub Releases updater: check for a newer release, download the Windows
//! installer, verify it, and launch it in silent mode.
//!
//! The updater only talks to the GitHub Releases API and the release asset URL
//! returned by that API. It never installs an update without a user action.
//! Builds and releases are produced by GitHub Actions; this module only
//! consumes published releases.
//!
//! In-app update installation is Windows-only: releases ship an Inno Setup
//! installer and a PowerShell relaunch helper. Other platforms can still check
//! the releases page from the app, but they do not download or run the Windows
//! installer.
//!
//! Installer contract: the release must contain an asset named
//! `OxidBit-Setup-<version>.exe` (see the release workflow). On install, a
//! hidden helper waits for the running OxidBit process to exit (releasing the
//! single-instance mutex and executable lock), then starts the installer with
//! `INSTALLER_ARGS`. The installer script must relaunch OxidBit after a
//! silent install; `/launch=0` suppresses that relaunch in CI tests.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use oxidbit_gui::{UpdateStatusUi, UpdateUi};
use reqwest::Client;
use reqwest::header::{ACCEPT, USER_AGENT};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::log;
use crate::settings::app_config_dir;

/// GitHub Releases API endpoint for the newest published, non-prerelease release.
pub const RELEASES_API_URL: &str =
    "https://api.github.com/repos/Co2Noss/oxidbit/releases/latest";
/// Fallback link for the release page and release notes.
pub const RELEASES_PAGE_URL: &str = "https://github.com/Co2Noss/oxidbit/releases/latest";
/// Prefix of the installer asset published with every release.
pub const INSTALLER_ASSET_PREFIX: &str = "OxidBit-Setup-";
/// Silent Inno Setup flags used by the relaunch helper. Do not add
/// `/launch=0`: the installer relaunches OxidBit when installation finishes.
#[cfg(windows)]
pub const INSTALLER_ARGS: [&str; 4] = [
    "/VERYSILENT",
    "/SUPPRESSMSGBOXES",
    "/NORESTART",
    "/CLOSEAPPLICATIONS",
];
/// Seconds the relaunch helper waits for the old OxidBit process to exit
/// before it starts the installer anyway. The old app closes in at most about
/// 21 seconds; the installer can still force-close it after this timeout.
#[cfg(windows)]
pub const RELAUNCH_WAIT_SECONDS: u64 = 45;
/// Seconds the relaunch helper waits for the installer process itself to exit.
/// The installer starts the new OxidBit and exits; the helper must not wait on
/// that child process. If the installer hangs past this limit, the helper kills
/// it and launches the previous executable again.
#[cfg(windows)]
pub const INSTALLER_WAIT_SECONDS: u64 = 300;
/// Hard cap for a downloaded installer. Keeps a bad response from filling disk.
pub const MAX_INSTALLER_BYTES: u64 = 160 * 1024 * 1024;
const MAX_RELEASE_JSON_BYTES: u64 = 2 * 1024 * 1024;
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const AUTO_CHECK_DELAY: Duration = Duration::from_secs(8);
const AUTO_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 3600);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(150);
const MAX_NOTES_CHARS: usize = 4000;

/// True when this build can download and install OxidBit updates in the app.
/// Only Windows builds include the Inno Setup installer and relaunch helper.
pub const UPDATES_SUPPORTED: bool = cfg!(windows);

/// User-facing message for update actions on platforms without in-app updates.
pub const UPDATES_UNSUPPORTED_MESSAGE: &str = "In-app updates are available on Windows only in this version. Download new releases from the GitHub releases page.";

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// PowerShell script for the hidden relaunch helper. It reads the installer
/// path, old process ID, current executable, and log path from environment
/// variables so no path or argument is interpolated into the script text.
#[cfg(windows)]
fn relaunch_helper_script() -> String {
    let args: Vec<String> = INSTALLER_ARGS
        .iter()
        .map(|arg| format!("'{}'", arg.replace('\'', "''")))
        .collect();
    let installer_wait_ms = INSTALLER_WAIT_SECONDS * 1000;
    format!(
        "$ErrorActionPreference = 'Stop'; \
         function Write-UpdateLog([string]$message) {{ try {{ Add-Content -LiteralPath $env:OXIDBIT_UPDATE_LOG -Value ('[' + (Get-Date).ToString('o') + '] ' + $message) -ErrorAction Stop }} catch {{ }} }}; \
         Write-UpdateLog ('helper started; waiting for old pid ' + $env:OXIDBIT_UPDATE_PID); \
         $installer = $null; \
         try {{ \
           Wait-Process -Id ([int]$env:OXIDBIT_UPDATE_PID) -Timeout {RELAUNCH_WAIT_SECONDS} -ErrorAction SilentlyContinue; \
           Write-UpdateLog 'starting installer'; \
           $installer = Start-Process -FilePath $env:OXIDBIT_UPDATE_INSTALLER -ArgumentList @({}) -PassThru; \
           if ($null -eq $installer) {{ throw 'installer did not start' }}; \
           if (-not $installer.WaitForExit({installer_wait_ms})) {{ throw 'installer timed out' }}; \
           $code = if ($null -eq $installer.ExitCode) {{ 0 }} else {{ $installer.ExitCode }}; \
           if ($code -ne 0) {{ throw ('installer exited with code ' + $code) }}; \
           Write-UpdateLog 'installer finished successfully'; \
           Remove-Item -LiteralPath $env:OXIDBIT_UPDATE_INSTALLER -Force -ErrorAction SilentlyContinue \
         }} catch {{ \
           if ($null -ne $installer -and -not $installer.HasExited) {{ try {{ $installer.Kill() }} catch {{ }} }}; \
           Write-UpdateLog ('update failed: ' + $_.Exception.Message); \
           try {{ Start-Process -FilePath $env:OXIDBIT_UPDATE_EXE | Out-Null; Write-UpdateLog 'relaunched previous OxidBit' }} catch {{ Write-UpdateLog ('could not relaunch previous OxidBit: ' + $_.Exception.Message) }} \
         }}",
        args.join(",")
    )
}

#[cfg(windows)]
fn powershell_executable() -> PathBuf {
    if let Some(root) = std::env::var_os("SystemRoot").filter(|value| !value.is_empty()) {
        let candidate = PathBuf::from(root)
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("powershell.exe")
}

#[cfg(windows)]
fn relaunch_helper_command(
    installer: &Path,
    current_exe: &Path,
    log_path: &Path,
) -> std::process::Command {
    let mut command = std::process::Command::new(powershell_executable());
    command
        .arg("-NoProfile")
        .arg("-NonInteractive")
        .arg("-WindowStyle")
        .arg("Hidden")
        .arg("-Command")
        .arg(relaunch_helper_script())
        .env("OXIDBIT_UPDATE_INSTALLER", installer)
        .env("OXIDBIT_UPDATE_EXE", current_exe)
        .env("OXIDBIT_UPDATE_LOG", log_path)
        .env("OXIDBIT_UPDATE_PID", std::process::id().to_string());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Start a hidden PowerShell helper that waits for this OxidBit process to
/// exit, then starts the verified installer with `INSTALLER_ARGS`.
///
/// The old process must exit before the installer starts so the single-instance
/// mutex is released before the installer's `[Run]` entry launches the new
/// version, and so the installer can replace an installed executable cleanly.
/// The helper reads its inputs from environment variables, so paths need no
/// shell quoting. It logs to `update.log` beside the installer. It waits only
/// on the installer process (with a timeout), not on the new OxidBit process
/// that the installer starts. If the installer cannot start, hangs, or exits
/// non-zero, the helper logs the failure and relaunches the previous
/// executable best-effort.
#[cfg(windows)]
pub fn spawn_relaunch_helper(installer: &Path) -> std::io::Result<()> {
    let current_exe = std::env::current_exe()?;
    let log_path = installer
        .parent()
        .map(|dir| dir.join("update.log"))
        .unwrap_or_else(|| PathBuf::from("update.log"));
    if let Some(parent) = log_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut command = relaunch_helper_command(installer, &current_exe, &log_path);
    command.spawn().map(|_| ())
}

/// In-app updates install a Windows executable, so other platforms return a
/// clear error instead of trying to start PowerShell.
#[cfg(not(windows))]
pub fn spawn_relaunch_helper(_installer: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        UPDATES_UNSUPPORTED_MESSAGE,
    ))
}

fn user_agent() -> String {
    format!("OxidBit/{}", current_version())
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn github_http_error(status: u16, rate_limited: bool) -> String {
    match status {
        404 => "No published GitHub release was found.".to_owned(),
        403 | 429 if rate_limited => {
            "GitHub Releases rate limit reached. Try again later.".to_owned()
        }
        _ => format!("GitHub Releases returned HTTP {status}."),
    }
}

/// Parse the numeric `major.minor.patch` part of a release tag or version.
/// An optional leading `v` and any `-prerelease` / `+build` suffix are ignored.
pub fn parse_version(input: &str) -> Option<[u64; 3]> {
    let raw = input.trim();
    let raw = raw
        .strip_prefix('v')
        .or_else(|| raw.strip_prefix('V'))
        .unwrap_or(raw);
    let core = raw.split(['-', '+']).next()?.trim();
    let mut parts = core.split('.');
    let major = parse_numeric_part(parts.next()?)?;
    let minor = match parts.next() {
        Some(part) => parse_numeric_part(part)?,
        None => 0,
    };
    let patch = match parts.next() {
        Some(part) => parse_numeric_part(part)?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some([major, minor, patch])
}

fn parse_numeric_part(part: &str) -> Option<u64> {
    if part.is_empty() || !part.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

/// Canonical three-part display version (`v0.2` becomes `0.2.0`).
pub fn normalize_version(input: &str) -> Option<String> {
    let parts = parse_version(input)?;
    Some(format!("{}.{}.{}", parts[0], parts[1], parts[2]))
}

/// True when `latest` is a strictly newer numeric version than `current`.
/// Unparseable versions are never treated as newer.
pub fn is_newer_version(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

fn truncate_notes(notes: String) -> String {
    let trimmed = notes.trim();
    if trimmed.chars().count() <= MAX_NOTES_CHARS {
        return trimmed.to_owned();
    }
    let mut out: String = trimmed.chars().take(MAX_NOTES_CHARS).collect();
    out.push('…');
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseSummary {
    pub version: String,
    pub tag: String,
    pub release_url: String,
    pub notes: String,
    pub published_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateRelease {
    pub summary: ReleaseSummary,
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size: Option<u64>,
    /// Lowercase hex SHA-256 required for the installer asset.
    pub asset_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckOutcome {
    Available(UpdateRelease),
    UpToDate(ReleaseSummary),
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: Option<bool>,
    #[serde(default)]
    prerelease: Option<bool>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: Option<u64>,
    /// GitHub release asset digest, for example `sha256:<64 hex>`.
    #[serde(default)]
    digest: Option<String>,
}

fn is_installer_asset_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.starts_with(&INSTALLER_ASSET_PREFIX.to_ascii_lowercase()) && lower.ends_with(".exe")
}

/// Parse `sha256:<64 hex>` into lowercase hex. Other digest forms are refused.
fn parse_sha256_digest(raw: &str) -> Option<String> {
    let (algorithm, hex) = raw.trim().split_once(':')?;
    if !algorithm.eq_ignore_ascii_case("sha256") {
        return None;
    }
    let hex = hex.trim();
    if hex.len() != 64 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(hex.to_ascii_lowercase())
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path)
        .map_err(|err| format!("Could not open update installer: {err}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|err| format!("Could not read update installer: {err}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex_encode(&hasher.finalize()))
}

fn validate_installer_sha256(path: &Path, expected: &str) -> Result<(), String> {
    let actual = sha256_file(path)?;
    if actual != expected {
        return Err(format!(
            "Downloaded update installer failed SHA-256 verification (expected {expected}, got {actual})."
        ));
    }
    Ok(())
}

fn trusted_release_asset_url(url: &str) -> bool {
    if url.chars().any(char::is_whitespace) {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://github.com/")
        && lower.contains("/co2noss/oxidbit/releases/download/")
}

/// Pick the installer asset for a release. The asset name must match
/// `OxidBit-Setup-<version>.exe` (case-insensitive) exactly; older or
/// differently named installers are rejected.
fn select_installer_asset<'a>(
    assets: &'a [GitHubAsset],
    version: &str,
) -> Result<&'a GitHubAsset, String> {
    let expected = format!("{INSTALLER_ASSET_PREFIX}{version}.exe");
    assets
        .iter()
        .find(|asset| {
            is_installer_asset_name(&asset.name)
                && asset.name.trim().eq_ignore_ascii_case(&expected)
        })
        .ok_or_else(|| {
            format!("Release v{version} has no matching installer asset (expected {expected}).")
        })
}

/// Parse a GitHub Releases API response and compare it with `current_version`.
pub fn parse_release_json(body: &str, current_version: &str) -> Result<CheckOutcome, String> {
    let release: GitHubRelease =
        serde_json::from_str(body).map_err(|err| format!("Invalid GitHub release response: {err}"))?;
    if release.draft == Some(true) || release.prerelease == Some(true) {
        return Err("The latest GitHub release is a draft or prerelease.".to_owned());
    }
    let raw_tag = release.tag_name.trim();
    let version = normalize_version(raw_tag)
        .ok_or_else(|| format!("Latest GitHub release tag '{raw_tag}' is not a version."))?;
    let summary = ReleaseSummary {
        version: version.clone(),
        tag: raw_tag.to_owned(),
        release_url: release
            .html_url
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| RELEASES_PAGE_URL.to_owned()),
        notes: truncate_notes(release.body.unwrap_or_default()),
        published_at: release.published_at.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()),
    };
    if !is_newer_version(&version, current_version) {
        return Ok(CheckOutcome::UpToDate(summary));
    }
    let asset = select_installer_asset(&release.assets, &version)?;
    let asset_url = asset.browser_download_url.trim().to_owned();
    if !trusted_release_asset_url(&asset_url) {
        return Err(format!(
            "Release v{version} has an installer download URL that is not from GitHub Releases."
        ));
    }
    if asset.size.is_some_and(|size| size > MAX_INSTALLER_BYTES) {
        return Err(format!(
            "Release v{version} installer is larger than the {} MiB update limit.",
            MAX_INSTALLER_BYTES / (1024 * 1024)
        ));
    }
    let raw_digest = asset.digest.as_deref().map(str::trim).unwrap_or("");
    if raw_digest.is_empty() {
        return Err(format!(
            "Release v{version} installer asset has no SHA-256 digest; update refused."
        ));
    }
    let asset_sha256 = parse_sha256_digest(raw_digest).ok_or_else(|| {
        format!("Release v{version} installer asset has an invalid SHA-256 digest; update refused.")
    })?;
    Ok(CheckOutcome::Available(UpdateRelease {
        summary,
        asset_name: asset.name.trim().to_owned(),
        asset_url,
        asset_size: asset.size,
        asset_sha256,
    }))
}

/// Request the latest published GitHub release and compare it with the running version.
pub async fn fetch_latest_release(
    client: &Client,
    current_version: &str,
) -> Result<CheckOutcome, String> {
    let response = client
        .get(RELEASES_API_URL)
        .header(USER_AGENT, user_agent())
        .header(ACCEPT, "application/vnd.github+json")
        .timeout(CHECK_TIMEOUT)
        .send()
        .await
        .map_err(|err| format!("Could not reach GitHub Releases: {err}"))?;
    let status = response.status();
    if !status.is_success() {
        let rate_limited = status.as_u16() == 429
            || response
                .headers()
                .get("x-ratelimit-remaining")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.trim() == "0");
        return Err(github_http_error(status.as_u16(), rate_limited));
    }
    if response
        .content_length()
        .is_some_and(|len| len > MAX_RELEASE_JSON_BYTES)
    {
        return Err("GitHub release response is too large.".to_owned());
    }
    let body = response
        .bytes()
        .await
        .map_err(|err| format!("Could not read GitHub release response: {err}"))?;
    if body.len() as u64 > MAX_RELEASE_JSON_BYTES {
        return Err("GitHub release response is too large.".to_owned());
    }
    let text = std::str::from_utf8(&body)
        .map_err(|_| "GitHub release response is not valid UTF-8.".to_owned())?;
    parse_release_json(text, current_version)
}

/// Check that a downloaded file looks like a Windows installer.
pub fn validate_installer_file(path: &Path) -> Result<u64, String> {
    let meta = fs::metadata(path)
        .map_err(|err| format!("Update installer file is missing: {err}"))?;
    if !meta.is_file() {
        return Err("Update installer path is not a file.".to_owned());
    }
    let len = meta.len();
    if len == 0 {
        return Err("Downloaded update installer is empty.".to_owned());
    }
    if len > MAX_INSTALLER_BYTES {
        return Err("Downloaded update installer is too large.".to_owned());
    }
    let mut file = fs::File::open(path)
        .map_err(|err| format!("Could not open update installer: {err}"))?;
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic)
        .map_err(|err| format!("Could not read update installer: {err}"))?;
    if &magic != b"MZ" {
        return Err("Downloaded update file is not a Windows executable.".to_owned());
    }
    Ok(len)
}

fn sanitize_version(version: &str) -> String {
    version
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

fn installer_target_path(version: &str) -> PathBuf {
    app_config_dir()
        .join("updates")
        .join(format!("OxidBit-Setup-{}.exe", sanitize_version(version)))
}

#[derive(Clone, Debug)]
pub struct DownloadJob {
    pub token: u64,
    pub release: UpdateRelease,
    pub target_path: PathBuf,
}

fn part_path(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}

/// Remove installers left by earlier update downloads. Only files named
/// `OxidBit-Setup-*.exe` (or their `.part` files) inside the updates folder
/// are touched; the current target is kept.
fn cleanup_stale_installers(dir: &Path, keep: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.as_path() == keep {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("oxidbit-setup-")
            && (lower.ends_with(".exe") || lower.ends_with(".exe.part"))
        {
            let _ = fs::remove_file(path);
        }
    }
}

/// Download the release installer into `job.target_path`.
///
/// The file is written to a `.part` file first, checked for the `MZ` header
/// and size cap, then renamed into place. Partial files are removed on error.
pub async fn download_installer<F>(
    client: &Client,
    job: &DownloadJob,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(u64, Option<u64>),
{
    let target = job.target_path.clone();
    let part = part_path(&target);
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|err| format!("Could not create updates folder: {err}"))?;
        cleanup_stale_installers(parent, &target);
    }
    let _ = tokio::fs::remove_file(&part).await;
    let _ = tokio::fs::remove_file(&target).await;

    let result = async {
        let response = client
            .get(&job.release.asset_url)
            .header(USER_AGENT, user_agent())
            .header(ACCEPT, "application/octet-stream")
            .timeout(DOWNLOAD_TIMEOUT)
            .send()
            .await
            .map_err(|err| format!("Could not download update from GitHub: {err}"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("GitHub update download returned HTTP {status}."));
        }
        let mut total = response.content_length().or(job.release.asset_size);
        if total.is_some_and(|size| size > MAX_INSTALLER_BYTES) {
            return Err(format!(
                "Update installer is larger than the {} MiB limit.",
                MAX_INSTALLER_BYTES / (1024 * 1024)
            ));
        }
        if total == Some(0) {
            total = None;
        }
        let mut response = response;
        let mut file = tokio::fs::File::create(&part)
            .await
            .map_err(|err| format!("Could not create update file: {err}"))?;
        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;
        let mut last_emit = Instant::now();
        on_progress(0, total);
        loop {
            let chunk = response
                .chunk()
                .await
                .map_err(|err| format!("Update download was interrupted: {err}"))?;
            let Some(chunk) = chunk else {
                break;
            };
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            if downloaded > MAX_INSTALLER_BYTES {
                return Err(format!(
                    "Update installer is larger than the {} MiB limit.",
                    MAX_INSTALLER_BYTES / (1024 * 1024)
                ));
            }
            hasher.update(&chunk);
            file.write_all(&chunk)
                .await
                .map_err(|err| format!("Could not write update file: {err}"))?;
            if last_emit.elapsed() >= PROGRESS_INTERVAL {
                on_progress(downloaded, total);
                last_emit = Instant::now();
            }
        }
        file.flush()
            .await
            .map_err(|err| format!("Could not finish writing update file: {err}"))?;
        file.sync_all()
            .await
            .map_err(|err| format!("Could not flush update file: {err}"))?;
        drop(file);
        if downloaded == 0 {
            return Err("GitHub returned an empty update file.".to_owned());
        }
        let actual = hex_encode(&hasher.finalize());
        if actual != job.release.asset_sha256 {
            return Err(format!(
                "Downloaded update installer failed SHA-256 verification (expected {}, got {actual}).",
                job.release.asset_sha256
            ));
        }
        validate_installer_file(&part)?;
        tokio::fs::rename(&part, &target)
            .await
            .map_err(|err| format!("Could not finalize update file: {err}"))?;
        on_progress(downloaded, total);
        Ok(target.clone())
    }
    .await;

    if result.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
        let _ = tokio::fs::remove_file(&target).await;
    }
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckNotice {
    None,
    Available { version: String },
    UpToDate { manual: bool },
    Error { manual: bool, message: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadNotice {
    None,
    Ready { version: String },
    Failed { message: String },
}

/// Runtime state for the updater. Kept separate from networking so the state
/// machine is easy to test without a running HTTP server.
pub struct Updater {
    ui: UpdateUi,
    client: Client,
    token_seq: u64,
    check_token: Option<u64>,
    check_manual: bool,
    download_token: Option<u64>,
    pending_release: Option<UpdateRelease>,
    pending_installer: Option<PathBuf>,
    next_auto_check: Option<Instant>,
}

fn auto_checks_enabled() -> bool {
    if std::env::var_os("OXIDBIT_DISABLE_UPDATE_CHECK").is_some() {
        return false;
    }
    // Headless smoke runs should stay deterministic and not call GitHub.
    !std::env::args().any(|arg| arg == "--smoke")
}

impl Updater {
    pub fn new() -> Self {
        let version = current_version().to_owned();
        let client = Client::builder()
            .user_agent(user_agent())
            .connect_timeout(Duration::from_secs(10))
            .timeout(DOWNLOAD_TIMEOUT)
            .build()
            .unwrap_or_else(|_| Client::new());
        let next_auto_check = (UPDATES_SUPPORTED && auto_checks_enabled())
            .then(|| Instant::now() + AUTO_CHECK_DELAY);
        Self {
            ui: UpdateUi {
                current_version: version,
                ..UpdateUi::default()
            },
            client,
            token_seq: 0,
            check_token: None,
            check_manual: false,
            download_token: None,
            pending_release: None,
            pending_installer: None,
            next_auto_check,
        }
    }

    pub fn client(&self) -> Client {
        self.client.clone()
    }

    pub fn ui(&self) -> UpdateUi {
        self.ui.clone()
    }

    fn next_token(&mut self) -> u64 {
        self.token_seq = self.token_seq.wrapping_add(1).max(1);
        self.token_seq
    }

    /// Start a manual or automatic check. Returns `None` when an operation is
    /// already in flight or an update is downloaded and waiting to install.
    pub fn begin_check(&mut self, manual: bool) -> Option<u64> {
        if !self.ui.can_check() {
            return None;
        }
        let token = self.next_token();
        self.check_token = Some(token);
        self.check_manual = manual;
        self.download_token = None;
        self.pending_release = None;
        self.pending_installer = None;
        self.ui.status = UpdateStatusUi::Checking;
        self.ui.error = None;
        self.ui.installer_ready = false;
        self.ui.progress = 0.0;
        self.ui.downloaded_bytes = 0;
        Some(token)
    }

    /// Start an automatic check when the startup delay or refresh timer is due.
    pub fn begin_auto_check(&mut self) -> Option<u64> {
        if self.ui.exit_requested {
            return None;
        }
        let now = Instant::now();
        let due = self.next_auto_check.is_some_and(|at| now >= at);
        if !due {
            return None;
        }
        self.next_auto_check = Some(now + AUTO_CHECK_INTERVAL);
        self.begin_check(false)
    }

    pub fn finish_check(&mut self, token: u64, result: Result<CheckOutcome, String>) -> CheckNotice {
        if self.check_token != Some(token) {
            return CheckNotice::None;
        }
        self.check_token = None;
        let manual = self.check_manual;
        self.ui.last_checked_unix = Some(now_unix());
        match result {
            Ok(CheckOutcome::Available(release)) => {
                let summary = &release.summary;
                self.ui.status = UpdateStatusUi::Available;
                self.ui.latest_version = Some(summary.version.clone());
                self.ui.release_url = Some(summary.release_url.clone());
                self.ui.notes = summary.notes.clone();
                self.ui.published_at = summary.published_at.clone();
                self.ui.asset_name = Some(release.asset_name.clone());
                self.ui.asset_size = release.asset_size;
                self.ui.downloaded_bytes = 0;
                self.ui.progress = 0.0;
                self.ui.error = None;
                self.ui.installer_ready = false;
                let version = summary.version.clone();
                self.pending_release = Some(release);
                self.pending_installer = None;
                CheckNotice::Available { version }
            }
            Ok(CheckOutcome::UpToDate(summary)) => {
                self.clear_update_details();
                self.ui.status = UpdateStatusUi::UpToDate;
                self.ui.latest_version = Some(summary.version);
                self.ui.release_url = Some(summary.release_url);
                self.ui.notes = summary.notes;
                self.ui.published_at = summary.published_at;
                self.ui.error = None;
                CheckNotice::UpToDate { manual }
            }
            Err(message) => {
                log::warn("updater", &format!("update check failed: {message}"));
                self.clear_update_details();
                self.ui.status = UpdateStatusUi::Error;
                self.ui.error = Some(message.clone());
                CheckNotice::Error { manual, message }
            }
        }
    }

    fn clear_update_details(&mut self) {
        self.pending_release = None;
        self.pending_installer = None;
        self.ui.latest_version = None;
        self.ui.release_url = None;
        self.ui.notes.clear();
        self.ui.published_at = None;
        self.ui.asset_name = None;
        self.ui.asset_size = None;
        self.ui.downloaded_bytes = 0;
        self.ui.progress = 0.0;
        self.ui.installer_ready = false;
    }

    /// Start downloading the installer for the available release.
    pub fn begin_download(&mut self) -> Option<DownloadJob> {
        let release = self.pending_release.clone()?;
        if self.ui.is_busy()
            || self.ui.installer_ready
            || self.ui.status == UpdateStatusUi::ReadyToInstall
            || self.pending_installer.is_some()
        {
            return None;
        }
        let token = self.next_token();
        self.download_token = Some(token);
        let target_path = installer_target_path(&release.summary.version);
        self.ui.status = UpdateStatusUi::Downloading;
        self.ui.error = None;
        self.ui.progress = 0.0;
        self.ui.downloaded_bytes = 0;
        self.ui.installer_ready = false;
        Some(DownloadJob {
            token,
            release,
            target_path,
        })
    }

    pub fn set_download_progress(&mut self, token: u64, downloaded: u64, total: Option<u64>) {
        if self.download_token != Some(token) || self.ui.status != UpdateStatusUi::Downloading {
            return;
        }
        self.ui.downloaded_bytes = downloaded;
        let total = total.or(self.ui.asset_size).filter(|size| *size > 0);
        self.ui.progress = total
            .map(|size| (downloaded as f32 / size as f32).clamp(0.0, 1.0))
            .unwrap_or(0.0);
    }

    pub fn finish_download(
        &mut self,
        token: u64,
        result: Result<PathBuf, String>,
    ) -> DownloadNotice {
        if self.download_token != Some(token) {
            return DownloadNotice::None;
        }
        self.download_token = None;
        let expected_sha = self
            .pending_release
            .as_ref()
            .map(|release| release.asset_sha256.clone());
        match result {
            Ok(path) => {
                let verified = validate_installer_file(&path).and_then(|len| {
                    let expected = expected_sha.as_deref().ok_or_else(|| {
                        "Update release checksum is missing; download refused.".to_owned()
                    })?;
                    validate_installer_sha256(&path, expected)?;
                    Ok(len)
                });
                match verified {
                    Ok(len) => {
                        self.pending_installer = Some(path);
                        self.ui.installer_ready = true;
                        self.ui.status = UpdateStatusUi::ReadyToInstall;
                        self.ui.downloaded_bytes = len;
                        self.ui.progress = 1.0;
                        if self.ui.asset_size.is_none() {
                            self.ui.asset_size = Some(len);
                        }
                        self.ui.error = None;
                        let version = self.ui.latest_version.clone().unwrap_or_default();
                        DownloadNotice::Ready { version }
                    }
                    Err(message) => {
                        let _ = fs::remove_file(&path);
                        self.fail_download(&message);
                        DownloadNotice::Failed { message }
                    }
                }
            }
            Err(message) => {
                self.fail_download(&message);
                DownloadNotice::Failed { message }
            }
        }
    }

    fn fail_download(&mut self, message: &str) {
        log::error("updater", &format!("update download failed: {message}"));
        self.pending_installer = None;
        self.ui.installer_ready = false;
        self.ui.status = UpdateStatusUi::Error;
        self.ui.error = Some(message.to_owned());
        self.ui.downloaded_bytes = 0;
        self.ui.progress = 0.0;
    }

    /// Return the verified installer path, or an error if it is missing or
    /// changed since download.
    pub fn prepare_install(&mut self) -> Result<PathBuf, String> {
        if self.ui.status == UpdateStatusUi::Installing {
            return Err("Update installation is already in progress.".to_owned());
        }
        if matches!(
            self.ui.status,
            UpdateStatusUi::Checking | UpdateStatusUi::Downloading
        ) {
            return Err("Wait for the current update operation to finish.".to_owned());
        }
        let Some(path) = self.pending_installer.clone() else {
            return Err("No downloaded update is ready to install.".to_owned());
        };
        let expected_sha = self
            .pending_release
            .as_ref()
            .map(|release| release.asset_sha256.clone());
        let verified = validate_installer_file(&path).and_then(|_| {
            let expected = expected_sha.as_deref().ok_or_else(|| {
                "Update release checksum is missing; install refused.".to_owned()
            })?;
            validate_installer_sha256(&path, expected)
        });
        match verified {
            Ok(()) => Ok(path),
            Err(message) => {
                log::error("updater", &format!("installer verification failed: {message}"));
                let _ = fs::remove_file(&path);
                self.pending_installer = None;
                self.pending_release = None;
                self.ui.installer_ready = false;
                self.ui.status = UpdateStatusUi::Error;
                self.ui.error = Some(message.clone());
                self.ui.progress = 0.0;
                Err(message)
            }
        }
    }

    /// Mark the installer as started. The UI must close the window so the
    /// installer can replace the executable and relaunch it.
    pub fn mark_installing(&mut self) {
        self.ui.status = UpdateStatusUi::Installing;
        self.ui.error = None;
        self.ui.exit_requested = true;
    }

    /// Record that launching the installer failed while keeping the verified
    /// installer so the user can try again.
    pub fn fail_install(&mut self, message: impl Into<String>) {
        let message = message.into();
        log::error("updater", &format!("update install failed: {message}"));
        self.ui.status = UpdateStatusUi::Error;
        self.ui.error = Some(message);
        self.ui.exit_requested = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release_json(tag: &str, assets: &str, extra: &str) -> String {
        format!(
            r#"{{
                "tag_name": "{tag}",
                "html_url": "https://github.com/Co2Noss/oxidbit/releases/tag/{tag}",
                "body": "Changes in {tag}",
                "published_at": "2026-12-27T00:00:00Z",
                {extra}
                "assets": [{assets}]
            }}"#
        )
    }

    const FAKE_INSTALLER: &[u8] = b"MZ fake installer";

    fn fake_installer_sha256() -> String {
        hex_encode(&Sha256::digest(FAKE_INSTALLER))
    }

    fn installer_asset(version: &str) -> String {
        let digest = fake_installer_sha256();
        format!(
            r#"{{
                "name": "OxidBit-Setup-{version}.exe",
                "browser_download_url": "https://github.com/Co2Noss/oxidbit/releases/download/v{version}/OxidBit-Setup-{version}.exe",
                "size": 12345678,
                "digest": "sha256:{digest}"
            }}"#
        )
    }

    fn next_patch_version() -> String {
        let mut parts = parse_version(current_version()).expect("crate version is semver");
        parts[2] += 1;
        format!("{}.{}.{}", parts[0], parts[1], parts[2])
    }

    fn portable_asset(version: &str) -> String {
        format!(
            r#"{{
                "name": "oxidbit.exe",
                "browser_download_url": "https://github.com/Co2Noss/oxidbit/releases/download/v{version}/oxidbit.exe",
                "size": 35581440
            }}"#
        )
    }

    #[test]
    fn next_patch_version_is_newer_than_crate_version() {
        assert!(is_newer_version(&next_patch_version(), current_version()));
    }

    #[test]
    fn version_parsing_and_comparison_are_numeric() {
        assert_eq!(parse_version("v0.2.0"), Some([0, 2, 0]));
        assert_eq!(parse_version("0.1"), Some([0, 1, 0]));
        assert_eq!(parse_version("1.2.3-beta.1"), Some([1, 2, 3]));
        assert_eq!(parse_version("bad"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert_eq!(normalize_version("v1.2"), Some("1.2.0".to_owned()));
        assert_eq!(normalize_version("nope"), None);

        assert!(is_newer_version("0.2.0", "0.1.0"));
        assert!(is_newer_version("0.1.10", "0.1.9"));
        assert!(is_newer_version("v1.0", "0.9.9"));
        assert!(!is_newer_version("v0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.1.0", "0.2.0"));
        assert!(!is_newer_version("garbage", "0.1.0"));
        assert!(!is_newer_version("0.2.0", "garbage"));
    }

    #[test]
    fn parses_available_release_and_requires_exact_installer_asset() {
        let next = next_patch_version();
        let tag = format!("v{next}");
        let expected_installer = format!("OxidBit-Setup-{next}.exe");
        let wrong_name_asset = r#"{
            "name": "OxidBit-Setup-0.0.1.exe",
            "browser_download_url": "https://github.com/Co2Noss/oxidbit/releases/download/v0.0.1/OxidBit-Setup-0.0.1.exe",
            "size": 1000
        }"#;
        let body = release_json(
            &tag,
            &format!(
                "{}, {}, {}",
                portable_asset(&next),
                wrong_name_asset,
                installer_asset(&next)
            ),
            "",
        );
        let outcome = parse_release_json(&body, current_version()).unwrap();
        let CheckOutcome::Available(release) = outcome else {
            panic!("expected an available update");
        };
        assert_eq!(release.summary.version, next);
        assert_eq!(release.summary.tag, tag);
        assert_eq!(release.summary.notes, format!("Changes in {tag}"));
        assert_eq!(release.asset_name, expected_installer);
        assert_eq!(release.asset_size, Some(12_345_678));
        assert_eq!(release.asset_sha256, fake_installer_sha256());
        assert_eq!(
            release.asset_url,
            format!(
                "https://github.com/Co2Noss/oxidbit/releases/download/{tag}/{expected_installer}"
            )
        );
        assert_eq!(
            release.summary.release_url,
            format!("https://github.com/Co2Noss/oxidbit/releases/tag/{tag}")
        );
    }

    #[test]
    fn rejects_installer_asset_for_different_version() {
        let next = next_patch_version();
        let tag = format!("v{next}");
        let older = installer_asset("0.0.1");
        let body = release_json(&tag, &older, "");
        let err = parse_release_json(&body, current_version()).unwrap_err();
        assert!(err.contains("no matching installer asset"));
        assert!(err.contains(&format!("OxidBit-Setup-{next}.exe")));
    }

    #[test]
    fn same_or_older_release_is_up_to_date() {
        let body = release_json("v0.1.0", "", "");
        let outcome = parse_release_json(&body, "0.1.0").unwrap();
        assert!(matches!(outcome, CheckOutcome::UpToDate(summary) if summary.version == "0.1.0"));

        let body = release_json("v0.0.9", "", "");
        let outcome = parse_release_json(&body, "0.1.0").unwrap();
        assert!(matches!(outcome, CheckOutcome::UpToDate(_)));

        let current_body = release_json(&format!("v{}", current_version()), "", "");
        let outcome = parse_release_json(&current_body, current_version()).unwrap();
        assert!(matches!(outcome, CheckOutcome::UpToDate(_)));
    }

    #[test]
    fn draft_prerelease_bad_tag_and_missing_asset_are_errors() {
        let draft = release_json("v0.2.0", &installer_asset("0.2.0"), r#""draft": true,"#);
        assert!(parse_release_json(&draft, "0.1.0")
            .unwrap_err()
            .contains("draft or prerelease"));
        let prerelease = release_json("v0.2.0", &installer_asset("0.2.0"), r#""prerelease": true,"#);
        assert!(parse_release_json(&prerelease, "0.1.0")
            .unwrap_err()
            .contains("draft or prerelease"));
        let bad_tag = release_json("nightly", "", "");
        assert!(parse_release_json(&bad_tag, "0.1.0")
            .unwrap_err()
            .contains("not a version"));
        let portable_only = release_json("v0.2.0", &portable_asset("0.2.0"), "");
        assert!(parse_release_json(&portable_only, "0.1.0")
            .unwrap_err()
            .contains("no matching installer asset"));
        let invalid_json = parse_release_json("{", "0.1.0");
        assert!(invalid_json.unwrap_err().contains("Invalid GitHub release"));
    }

    #[test]
    fn rejects_untrusted_or_oversized_installer_asset() {
        let evil = r#"{
            "name": "OxidBit-Setup-0.2.0.exe",
            "browser_download_url": "https://evil.example/OxidBit-Setup-0.2.0.exe",
            "size": 1234
        }"#;
        let body = release_json("v0.2.0", evil, "");
        assert!(parse_release_json(&body, "0.1.0")
            .unwrap_err()
            .contains("not from GitHub Releases"));

        let huge = r#"{
            "name": "OxidBit-Setup-0.2.0.exe",
            "browser_download_url": "https://github.com/Co2Noss/oxidbit/releases/download/v0.2.0/OxidBit-Setup-0.2.0.exe",
            "size": 999999999999
        }"#;
        let body = release_json("v0.2.0", huge, "");
        assert!(parse_release_json(&body, "0.1.0")
            .unwrap_err()
            .contains("update limit"));
    }

    #[test]
    fn rejects_missing_and_malformed_installer_digest() {
        let missing = r#"{
            "name": "OxidBit-Setup-0.2.0.exe",
            "browser_download_url": "https://github.com/Co2Noss/oxidbit/releases/download/v0.2.0/OxidBit-Setup-0.2.0.exe",
            "size": 1234
        }"#;
        let body = release_json("v0.2.0", missing, "");
        assert!(parse_release_json(&body, "0.1.0")
            .unwrap_err()
            .contains("no SHA-256 digest"));

        for bad in ["sha512:abcd", "sha256:abc", &format!("sha256:{}", "g".repeat(64))] {
            let asset = format!(
                r#"{{
                    "name": "OxidBit-Setup-0.2.0.exe",
                    "browser_download_url": "https://github.com/Co2Noss/oxidbit/releases/download/v0.2.0/OxidBit-Setup-0.2.0.exe",
                    "size": 1234,
                    "digest": "{bad}"
                }}"#
            );
            let body = release_json("v0.2.0", &asset, "");
            assert!(parse_release_json(&body, "0.1.0")
                .unwrap_err()
                .contains("invalid SHA-256 digest"));
        }
        assert_eq!(
            parse_sha256_digest(&format!("SHA256:{}", fake_installer_sha256().to_uppercase())),
            Some(fake_installer_sha256())
        );
    }

    #[test]
    fn installer_name_and_trusted_url_rules() {
        assert!(is_installer_asset_name("OxidBit-Setup-0.2.0.exe"));
        assert!(is_installer_asset_name("oxidbit-setup-0.2.0.EXE"));
        assert!(!is_installer_asset_name("oxidbit.exe"));
        assert!(!is_installer_asset_name("OxidBit-Setup-0.2.0.msi"));
        assert!(trusted_release_asset_url(
            "https://github.com/Co2Noss/oxidbit/releases/download/v0.2.0/OxidBit-Setup-0.2.0.exe"
        ));
        assert!(!trusted_release_asset_url(
            "http://github.com/Co2Noss/oxidbit/releases/download/v0.2.0/OxidBit-Setup-0.2.0.exe"
        ));
        assert!(!trusted_release_asset_url(
            "https://github.com/other/repo/releases/download/v0.2.0/OxidBit-Setup-0.2.0.exe"
        ));
    }

    #[test]
    fn update_state_machine_check_download_install() {
        let next = next_patch_version();
        let tag = format!("v{next}");
        let installer_name = format!("OxidBit-Setup-{next}.exe");
        let mut updater = Updater::new();
        updater.next_auto_check = None;
        assert_eq!(updater.ui().status, UpdateStatusUi::Idle);
        assert!(updater.ui().current_version == current_version());

        let token = updater.begin_check(true).expect("check starts");
        assert_eq!(updater.ui().status, UpdateStatusUi::Checking);
        assert!(updater.begin_check(true).is_none());
        assert!(updater.begin_download().is_none());

        let body = release_json(&tag, &installer_asset(&next), "");
        let outcome = parse_release_json(&body, current_version()).unwrap();
        let notice = updater.finish_check(token, Ok(outcome));
        assert!(matches!(notice, CheckNotice::Available { version } if version == next));
        assert_eq!(updater.ui().status, UpdateStatusUi::Available);
        assert!(updater.ui().last_checked_unix.is_some());
        assert_eq!(updater.ui().latest_version.as_deref(), Some(next.as_str()));
        assert!(updater.ui().can_download());
        assert!(!updater.ui().can_install());
        // Stale tokens are ignored.
        assert_eq!(updater.finish_check(token, Err("late".into())), CheckNotice::None);

        let job = updater.begin_download().expect("download starts");
        assert_eq!(updater.ui().status, UpdateStatusUi::Downloading);
        assert!(updater.begin_check(true).is_none());
        updater.set_download_progress(job.token, 50, Some(100));
        assert!((updater.ui().progress - 0.5).abs() < 0.001);
        // A stale progress event does not change state.
        updater.set_download_progress(job.token + 99, 90, Some(100));
        assert!((updater.ui().progress - 0.5).abs() < 0.001);

        // Failed download keeps release info for a retry.
        let failed = updater.finish_download(job.token, Err("network down".into()));
        assert!(matches!(failed, DownloadNotice::Failed { .. }));
        assert_eq!(updater.ui().status, UpdateStatusUi::Error);
        assert!(updater.ui().can_download());
        assert_eq!(updater.ui().error.as_deref(), Some("network down"));

        let job = updater.begin_download().expect("retry starts");
        let dir = tempfile::tempdir().unwrap();
        let installer = dir.path().join(&installer_name);
        fs::write(&installer, FAKE_INSTALLER).unwrap();
        let ready = updater.finish_download(job.token, Ok(installer.clone()));
        assert!(matches!(ready, DownloadNotice::Ready { version } if version == next));
        assert_eq!(updater.ui().status, UpdateStatusUi::ReadyToInstall);
        assert!(updater.ui().installer_ready);
        assert!(updater.ui().can_install());
        assert!(!updater.ui().can_download());
        assert_eq!(updater.ui().progress, 1.0);

        let prepared = updater.prepare_install().unwrap();
        assert_eq!(prepared, installer);
        updater.mark_installing();
        assert_eq!(updater.ui().status, UpdateStatusUi::Installing);
        assert!(updater.ui().exit_requested);
        assert!(updater.prepare_install().is_err());
    }

    #[test]
    fn invalid_installer_file_is_rejected_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let bogus = dir.path().join("bogus.exe");
        fs::write(&bogus, b"not an exe").unwrap();
        assert!(validate_installer_file(&bogus)
            .unwrap_err()
            .contains("not a Windows executable"));

        let next = next_patch_version();
        let tag = format!("v{next}");
        let mut updater = Updater::new();
        updater.next_auto_check = None;
        let body = release_json(&tag, &installer_asset(&next), "");
        let outcome = parse_release_json(&body, current_version()).unwrap();
        let token = updater.begin_check(true).unwrap();
        updater.finish_check(token, Ok(outcome));
        let job = updater.begin_download().unwrap();
        let notice = updater.finish_download(job.token, Ok(bogus.clone()));
        assert!(matches!(notice, DownloadNotice::Failed { .. }));
        assert!(!bogus.exists());
        assert_eq!(updater.ui().status, UpdateStatusUi::Error);
        assert!(!updater.ui().installer_ready);
    }

    #[test]
    fn check_errors_clear_details_and_auto_check_is_rate_limited() {
        let mut updater = Updater::new();
        updater.next_auto_check = Some(Instant::now() - Duration::from_secs(1));
        let token = updater.begin_auto_check().expect("auto check due");
        let notice = updater.finish_check(token, Err("offline".into()));
        assert!(matches!(notice, CheckNotice::Error { manual: false, .. }));
        assert_eq!(updater.ui().status, UpdateStatusUi::Error);
        assert_eq!(updater.ui().error.as_deref(), Some("offline"));
        assert!(updater.ui().latest_version.is_none());
        // The next auto check is scheduled hours away.
        assert!(updater.begin_auto_check().is_none());

        let token = updater.begin_check(true).unwrap();
        let notice = updater.finish_check(token, Ok(CheckOutcome::UpToDate(ReleaseSummary {
            version: current_version().to_owned(),
            tag: format!("v{}", current_version()),
            release_url: RELEASES_PAGE_URL.to_owned(),
            notes: String::new(),
            published_at: None,
        })));
        assert_eq!(notice, CheckNotice::UpToDate { manual: true });
        assert_eq!(updater.ui().status, UpdateStatusUi::UpToDate);
        assert!(updater.ui().latest_version.is_some());
        assert!(updater.ui().error.is_none());
    }

    #[test]
    fn update_capability_and_unsupported_message_are_consistent() {
        assert_eq!(UPDATES_SUPPORTED, cfg!(windows));
        assert!(UPDATES_UNSUPPORTED_MESSAGE.contains("Windows only"));
        assert!(UPDATES_UNSUPPORTED_MESSAGE.contains("GitHub releases"));
        assert!(RELEASES_PAGE_URL.starts_with("https://github.com/"));
    }

    #[cfg(windows)]
    #[test]
    fn relaunch_helper_waits_for_old_process_and_starts_installer_silently() {
        let script = relaunch_helper_script();
        assert!(script.contains("$ErrorActionPreference = 'Stop'"));
        assert!(!script.contains("$ErrorActionPreference = 'SilentlyContinue'"));
        assert!(script.contains("Write-UpdateLog"));
        assert!(script.contains("$env:OXIDBIT_UPDATE_LOG"));
        assert!(script.contains("$env:OXIDBIT_UPDATE_EXE"));
        assert!(script.contains("Wait-Process -Id ([int]$env:OXIDBIT_UPDATE_PID)"));
        assert!(script.contains(format!("-Timeout {RELAUNCH_WAIT_SECONDS}").as_str()));
        assert!(script.contains("Start-Process -FilePath $env:OXIDBIT_UPDATE_INSTALLER"));
        assert!(script.contains("-PassThru"));
        assert!(!script.contains("-Wait"));
        assert!(script.contains("$installer = $null"));
        assert!(script.contains("if ($null -eq $installer)"));
        assert!(script.contains(format!("WaitForExit({})", INSTALLER_WAIT_SECONDS * 1000).as_str()));
        assert!(script.contains("'installer timed out'"));
        assert!(script.contains("$installer.Kill()"));
        assert!(script.contains("$installer.ExitCode"));
        assert!(script.contains("Remove-Item -LiteralPath $env:OXIDBIT_UPDATE_INSTALLER"));
        assert!(script.contains("Start-Process -FilePath $env:OXIDBIT_UPDATE_EXE"));
        for arg in INSTALLER_ARGS {
            assert!(script.contains(format!("'{arg}'").as_str()));
        }
        assert!(INSTALLER_ARGS.contains(&"/VERYSILENT"));
        assert!(INSTALLER_ARGS.contains(&"/SUPPRESSMSGBOXES"));
        assert!(INSTALLER_ARGS.contains(&"/NORESTART"));
        assert!(INSTALLER_ARGS.contains(&"/CLOSEAPPLICATIONS"));
        // The installer itself must relaunch OxidBit after a silent update.
        assert!(!INSTALLER_ARGS.iter().any(|arg| arg.eq_ignore_ascii_case("/launch=0")));
    }

    #[cfg(windows)]
    #[test]
    fn relaunch_helper_command_sets_environment_contract() {
        let installer = Path::new(
            r"C:\Users\Test User\AppData\Roaming\OxidBit\updates\OxidBit-Setup-9.9.9.exe",
        );
        let exe = Path::new(r"C:\Program Files\OxidBit\oxidbit.exe");
        let log = Path::new(r"C:\Users\Test User\AppData\Roaming\OxidBit\updates\update.log");
        let command = relaunch_helper_command(installer, exe, log);
        let env_value = |key: &str| {
            command
                .get_envs()
                .find(|(name, _)| *name == std::ffi::OsStr::new(key))
                .and_then(|(_, value)| value)
                .map(|value| value.to_os_string())
        };
        assert_eq!(
            env_value("OXIDBIT_UPDATE_INSTALLER"),
            Some(installer.as_os_str().to_os_string())
        );
        assert_eq!(
            env_value("OXIDBIT_UPDATE_EXE"),
            Some(exe.as_os_str().to_os_string())
        );
        assert_eq!(
            env_value("OXIDBIT_UPDATE_LOG"),
            Some(log.as_os_str().to_os_string())
        );
        assert_eq!(
            env_value("OXIDBIT_UPDATE_PID"),
            Some(std::process::id().to_string().into())
        );
    }

    #[cfg(windows)]
    #[test]
    fn relaunch_helper_script_parses_in_windows_powershell() {
        let dir = tempfile::tempdir().unwrap();
        let script_path = dir.path().join("relaunch-helper.ps1");
        fs::write(&script_path, relaunch_helper_script()).unwrap();
        let output = std::process::Command::new(powershell_executable())
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "try { $null = [scriptblock]::Create((Get-Content -Raw -LiteralPath $env:OXIDBIT_HELPER_TEST_SCRIPT)); exit 0 } catch { Write-Error $_; exit 1 }",
            ])
            .env("OXIDBIT_HELPER_TEST_SCRIPT", &script_path)
            .output()
            .expect("run Windows PowerShell parser");
        assert!(
            output.status.success(),
            "PowerShell parse failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn failed_installer_launch_keeps_verified_installer_for_retry() {
        let next = next_patch_version();
        let tag = format!("v{next}");
        let dir = tempfile::tempdir().unwrap();
        let installer = dir.path().join(format!("OxidBit-Setup-{next}.exe"));
        fs::write(&installer, FAKE_INSTALLER).unwrap();
        let mut updater = Updater::new();
        updater.next_auto_check = None;
        let body = release_json(&tag, &installer_asset(&next), "");
        let outcome = parse_release_json(&body, current_version()).unwrap();
        let token = updater.begin_check(true).unwrap();
        updater.finish_check(token, Ok(outcome));
        let job = updater.begin_download().unwrap();
        assert!(matches!(
            updater.finish_download(job.token, Ok(installer.clone())),
            DownloadNotice::Ready { .. }
        ));

        updater.mark_installing();
        assert!(updater.ui().exit_requested);
        updater.fail_install("helper could not start");
        assert_eq!(updater.ui().status, UpdateStatusUi::Error);
        assert_eq!(updater.ui().error.as_deref(), Some("helper could not start"));
        assert!(!updater.ui().exit_requested);
        assert!(updater.ui().installer_ready);
        assert!(updater.ui().can_install());
        assert!(!updater.ui().can_download());
        assert_eq!(updater.prepare_install().unwrap(), installer);
    }

    #[test]
    fn finish_download_rejects_sha256_mismatch_and_deletes_file() {
        let next = next_patch_version();
        let tag = format!("v{next}");
        let dir = tempfile::tempdir().unwrap();
        let installer = dir.path().join(format!("OxidBit-Setup-{next}.exe"));
        let mut updater = Updater::new();
        updater.next_auto_check = None;
        let body = release_json(&tag, &installer_asset(&next), "");
        let outcome = parse_release_json(&body, current_version()).unwrap();
        let token = updater.begin_check(true).unwrap();
        updater.finish_check(token, Ok(outcome));
        let job = updater.begin_download().unwrap();
        fs::write(&installer, b"MZ wrong installer bytes").unwrap();
        let notice = updater.finish_download(job.token, Ok(installer.clone()));
        assert!(matches!(
            notice,
            DownloadNotice::Failed { ref message } if message.contains("SHA-256 verification")
        ));
        assert!(!installer.exists());
        assert_eq!(updater.ui().status, UpdateStatusUi::Error);
    }

    #[test]
    fn tampered_installer_is_rejected_before_install() {
        let next = next_patch_version();
        let tag = format!("v{next}");
        let dir = tempfile::tempdir().unwrap();
        let installer = dir.path().join(format!("OxidBit-Setup-{next}.exe"));
        fs::write(&installer, FAKE_INSTALLER).unwrap();
        let mut updater = Updater::new();
        updater.next_auto_check = None;
        let body = release_json(&tag, &installer_asset(&next), "");
        let outcome = parse_release_json(&body, current_version()).unwrap();
        let token = updater.begin_check(true).unwrap();
        updater.finish_check(token, Ok(outcome));
        let job = updater.begin_download().unwrap();
        assert!(matches!(
            updater.finish_download(job.token, Ok(installer.clone())),
            DownloadNotice::Ready { .. }
        ));
        fs::write(&installer, b"MZ tampered installer").unwrap();
        let err = updater.prepare_install().unwrap_err();
        assert!(err.contains("SHA-256 verification"));
        assert!(!installer.exists());
        assert_eq!(updater.ui().status, UpdateStatusUi::Error);
        assert!(!updater.ui().installer_ready);
    }

    #[test]
    fn stale_installers_are_removed_before_download() {
        let dir = tempfile::tempdir().unwrap();
        let keep = dir.path().join("OxidBit-Setup-0.2.0.exe");
        let old = dir.path().join("OxidBit-Setup-0.1.0.exe");
        let old_part = dir.path().join("OxidBit-Setup-0.1.5.exe.part");
        let unrelated = dir.path().join("notes.txt");
        for path in [&keep, &old, &old_part, &unrelated] {
            fs::write(path, b"data").unwrap();
        }
        cleanup_stale_installers(dir.path(), &keep);
        assert!(keep.exists());
        assert!(unrelated.exists());
        assert!(!old.exists());
        assert!(!old_part.exists());
    }

    #[test]
    fn github_http_errors_explain_missing_release_and_rate_limit() {
        assert_eq!(
            github_http_error(404, false),
            "No published GitHub release was found."
        );
        assert_eq!(
            github_http_error(403, true),
            "GitHub Releases rate limit reached. Try again later."
        );
        assert_eq!(
            github_http_error(429, true),
            "GitHub Releases rate limit reached. Try again later."
        );
        assert_eq!(
            github_http_error(403, false),
            "GitHub Releases returned HTTP 403."
        );
        assert_eq!(github_http_error(500, false), "GitHub Releases returned HTTP 500.");
    }
}
