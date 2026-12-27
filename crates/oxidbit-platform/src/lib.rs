//! Windows platform integration for OxidBit.
//!
//! This crate keeps all operating-system specific glue in one place:
//!
//! * App paths (`%APPDATA%\OxidBit`, `%LOCALAPPDATA%\OxidBit`, downloads).
//! * Current-user (`HKCU`) registration for `magnet:` links and `.torrent` files.
//!   Registration is never automatic; the app or a script calls it explicitly.
//! * Native file/folder pickers, Explorer and URL launching, NordVPN detection.
//! * Small pure helpers: magnet argument extraction and human-readable
//!   byte/speed/ETA/ratio formatting.
//! * A single-instance forwarder on `127.0.0.1:47823` that accepts `magnet:`
//!   lines and existing `.torrent` file paths from other local OxidBit processes.
//!
//! Registry helpers touch only `HKEY_CURRENT_USER\Software\Classes`. They mark
//! the keys they create with `OxidBitOwned = "1"` so unregistering never removes
//! a handler that belongs to another application.

use std::collections::VecDeque;
use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use thiserror::Error;
use winreg::RegKey;
#[cfg(windows)]
use winreg::RegValue;
#[cfg(windows)]
use winreg::enums::RegType;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};

/// Local TCP port used to forward magnet links to an already running OxidBit.
pub const SINGLE_INSTANCE_PORT: u16 = 47823;

const SINGLE_INSTANCE_ADDR: &str = "127.0.0.1:47823";

const MAGNET_KEY: &str = r"Software\Classes\magnet";
const TORRENT_EXT_KEY: &str = r"Software\Classes\.torrent";
const TORRENT_PROGID: &str = "OxidBit.torrent";
const TORRENT_PROGID_KEY: &str = r"Software\Classes\OxidBit.torrent";
const OPEN_WITH_PROGIDS_SUBKEY: &str = "OpenWithProgids";
const OWNED_VALUE: &str = "OxidBitOwned";

const MAX_MAGNET_LEN: usize = 8 * 1024;
const MAX_LINKS_PER_CALL: usize = 32;
const MAX_QUEUED_LINKS: usize = 256;
const MAX_FORWARD_BYTES: u64 = 64 * 1024;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Errors returned by the platform helpers.
#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("invalid path: {0}")]
    InvalidPath(String),
    #[error("the NordVPN app was not found")]
    NordVpnNotFound,
    #[error("unsupported URL: only absolute http:// and https:// URLs are allowed")]
    UnsupportedUrl,
    #[error("registry operation was rejected: {0}")]
    Registry(String),
}

// ---------------------------------------------------------------------------
// Paths and elevation
// ---------------------------------------------------------------------------

/// `%APPDATA%\OxidBit` (roaming config, settings, logs).
///
/// The directory is not created by this function.
pub fn config_dir() -> PathBuf {
    if let Some(appdata) = env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(appdata).join("OxidBit");
    }
    if let Some(profile) = env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        return PathBuf::from(profile)
            .join("AppData")
            .join("Roaming")
            .join("OxidBit");
    }
    PathBuf::from(".oxidbit").join("config")
}

/// `%LOCALAPPDATA%\OxidBit` (runtime files, session state, extracted DLLs).
///
/// The directory is not created by this function.
pub fn data_dir() -> PathBuf {
    if let Some(local) = env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(local).join("OxidBit");
    }
    if let Some(profile) = env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        return PathBuf::from(profile)
            .join("AppData")
            .join("Local")
            .join("OxidBit");
    }
    PathBuf::from(".oxidbit").join("data")
}

/// `%USERPROFILE%\Downloads\OxidBit` (default download folder).
///
/// The directory is not created by this function.
pub fn default_download_dir() -> PathBuf {
    if let Some(profile) = env::var_os("USERPROFILE")
        .filter(|v| !v.is_empty())
        .or_else(|| env::var_os("HOME").filter(|v| !v.is_empty()))
    {
        return PathBuf::from(profile).join("Downloads").join("OxidBit");
    }
    PathBuf::from("Downloads").join("OxidBit")
}

/// Create a directory and any missing parents.
pub fn ensure_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)
}

/// Return `true` when the current process runs with an elevated (administrator)
/// token. The result is cached after the first check.
pub fn is_elevated() -> bool {
    static CACHE: OnceLock<bool> = OnceLock::new();
    *CACHE.get_or_init(|| {
        let script = "([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)";
        let output = hidden_command("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                script,
            ])
            .output();
        match output {
            Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
                .trim()
                .eq_ignore_ascii_case("true"),
            _ => false,
        }
    })
}

// ---------------------------------------------------------------------------
// Registry: magnet: protocol and .torrent files (HKCU only)
// ---------------------------------------------------------------------------

fn validate_exe(exe_path: &Path) -> Result<String, PlatformError> {
    if !exe_path.is_absolute() {
        return Err(PlatformError::InvalidPath(format!(
            "executable path must be absolute: {}",
            exe_path.display()
        )));
    }
    if !exe_path.is_file() {
        return Err(PlatformError::InvalidPath(format!(
            "executable does not exist: {}",
            exe_path.display()
        )));
    }
    let exe = exe_path.to_string_lossy().into_owned();
    if exe.contains('"') || exe.chars().any(|c| c.is_control()) {
        return Err(PlatformError::InvalidPath(
            "executable path contains unsupported characters".to_string(),
        ));
    }
    Ok(exe)
}

fn open_command(exe: &str) -> String {
    format!("\"{exe}\" \"%1\"")
}

fn icon_command(exe: &str) -> String {
    format!("\"{exe}\",0")
}

fn read_reg_string(key_path: &str, value_name: &str) -> Option<String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu.open_subkey_with_flags(key_path, KEY_READ).ok()?;
    key.get_value::<String, _>(value_name).ok()
}

fn is_not_found(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::NotFound || err.raw_os_error() == Some(2)
}

/// Delete `key_path` only when it carries the `OxidBitOwned` marker.
/// Returns `true` when a key was deleted.
fn delete_owned_key(key_path: &str) -> Result<bool, PlatformError> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match hkcu.open_subkey_with_flags(key_path, KEY_READ) {
        Ok(key) => {
            let owned = key.get_value::<String, _>(OWNED_VALUE).ok().as_deref() == Some("1");
            drop(key);
            if owned {
                hkcu.delete_subkey_all(key_path)?;
                Ok(true)
            } else {
                Ok(false)
            }
        }
        Err(err) if is_not_found(&err) => Ok(false),
        Err(err) => Err(err.into()),
    }
}

fn command_contains_exe(command: &str, exe_path: Option<&Path>) -> bool {
    let command = command.trim().to_ascii_lowercase().replace('/', "\\");
    if command.is_empty() {
        return false;
    }
    match exe_path {
        Some(path) => {
            let raw = path
                .to_string_lossy()
                .to_ascii_lowercase()
                .replace('/', "\\");
            let exe = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
            !exe.is_empty() && command.contains(exe)
        }
        None => command.contains("oxidbit"),
    }
}

fn read_progid_command(progid_key: &str) -> Option<String> {
    read_reg_string(&format!(r"{progid_key}\shell\open\command"), "")
}

fn register_progid(progid_key: &str, friendly_name: &str, exe: &str) -> Result<(), PlatformError> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu.create_subkey(progid_key)?;
    key.set_value("", &friendly_name)?;
    key.set_value(OWNED_VALUE, &"1")?;
    let (icon_key, _) = key.create_subkey("DefaultIcon")?;
    icon_key.set_value("", &icon_command(exe))?;
    let (command_key, _) = key.create_subkey(r"shell\open\command")?;
    command_key.set_value("", &open_command(exe))?;
    Ok(())
}

/// Register OxidBit as the current user's handler for `magnet:` links.
///
/// Writes `HKCU\Software\Classes\magnet` and marks the key as OxidBit-owned.
/// No administrator rights are needed and nothing is changed outside HKCU.
pub fn register_magnet_protocol(exe_path: &Path) -> Result<(), PlatformError> {
    let exe = validate_exe(exe_path)?;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu.create_subkey(MAGNET_KEY)?;
    key.set_value("", &"URL:Magnet link")?;
    key.set_value("URL Protocol", &"")?;
    key.set_value(OWNED_VALUE, &"1")?;
    let (icon_key, _) = key.create_subkey("DefaultIcon")?;
    icon_key.set_value("", &icon_command(&exe))?;
    let (command_key, _) = key.create_subkey(r"shell\open\command")?;
    command_key.set_value("", &open_command(&exe))?;
    Ok(())
}

/// Remove OxidBit's `magnet:` handler, but only if OxidBit registered it.
///
/// If another application currently owns `magnet:`, this is a no-op.
pub fn unregister_magnet_protocol() -> Result<(), PlatformError> {
    let _ = delete_owned_key(MAGNET_KEY)?;
    Ok(())
}

/// Check whether the current user's `magnet:` handler points at OxidBit.
///
/// When `exe_path` is given, the registered command must point at that exact
/// executable. When it is `None`, any command mentioning `oxidbit` counts.
pub fn is_magnet_protocol_registered(exe_path: Option<&Path>) -> bool {
    match read_progid_command(MAGNET_KEY) {
        Some(command) => command_contains_exe(&command, exe_path),
        None => false,
    }
}

fn is_our_torrent_progid(value: &str) -> bool {
    value.eq_ignore_ascii_case(TORRENT_PROGID)
}

/// Empty `REG_NONE` value that marks our ProgID in `OpenWithProgids`.
fn open_with_progid_value() -> RegValue {
    RegValue {
        bytes: Vec::new(),
        vtype: RegType::REG_NONE,
    }
}

/// Register OxidBit as the current user's handler for `.torrent` files.
///
/// Writes `HKCU\Software\Classes\.torrent`, adds `OxidBit.torrent` to
/// `.torrent\OpenWithProgids`, and writes the `OxidBit.torrent` ProgID.
/// The caller should only do this after an explicit user choice.
pub fn register_torrent_file(exe_path: &Path) -> Result<(), PlatformError> {
    let exe = validate_exe(exe_path)?;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (ext_key, _) = hkcu.create_subkey(TORRENT_EXT_KEY)?;
    ext_key.set_value("", &TORRENT_PROGID)?;
    let (open_with_key, _) = ext_key.create_subkey(OPEN_WITH_PROGIDS_SUBKEY)?;
    open_with_key.set_raw_value(TORRENT_PROGID, &open_with_progid_value())?;
    register_progid(TORRENT_PROGID_KEY, "BitTorrent File", &exe)
}

/// Remove OxidBit's `.torrent` ProgID, its `OpenWithProgids` entry, and clear
/// the extension default only if it still points at OxidBit. Other
/// applications' associations are untouched.
pub fn unregister_torrent_file() -> Result<(), PlatformError> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match hkcu.open_subkey_with_flags(TORRENT_EXT_KEY, KEY_READ | KEY_WRITE) {
        Ok(key) => {
            let current: Option<String> = key.get_value("").ok();
            if current.as_deref().is_some_and(is_our_torrent_progid) {
                key.set_value("", &"")?;
            }
        }
        Err(err) if is_not_found(&err) => {}
        Err(err) => return Err(err.into()),
    }
    let open_with_path = format!(r"{TORRENT_EXT_KEY}\{OPEN_WITH_PROGIDS_SUBKEY}");
    match hkcu.open_subkey_with_flags(&open_with_path, KEY_READ | KEY_WRITE) {
        Ok(key) => match key.delete_value(TORRENT_PROGID) {
            Ok(()) => {}
            Err(err) if is_not_found(&err) => {}
            Err(err) => return Err(err.into()),
        },
        Err(err) if is_not_found(&err) => {}
        Err(err) => return Err(err.into()),
    }
    let _ = delete_owned_key(TORRENT_PROGID_KEY)?;
    Ok(())
}

/// Check whether `.torrent` files are currently associated with OxidBit.
pub fn is_torrent_file_registered(exe_path: Option<&Path>) -> bool {
    let ext_default = read_reg_string(TORRENT_EXT_KEY, "");
    if !ext_default
        .as_deref()
        .is_some_and(|value| value.eq_ignore_ascii_case(TORRENT_PROGID))
    {
        return false;
    }
    match read_progid_command(TORRENT_PROGID_KEY) {
        Some(command) => command_contains_exe(&command, exe_path),
        None => false,
    }
}

// ---------------------------------------------------------------------------
// Native dialogs and shell launching
// ---------------------------------------------------------------------------

/// Show a native Windows open-file dialog. Blocks until the user chooses a file
/// or cancels. Call it from a blocking task, not from the UI thread.
pub fn pick_file(patterns: &[(&str, &[&str])], title: &str) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    for (label, extensions) in patterns {
        dialog = dialog.add_filter(*label, extensions);
    }
    dialog.pick_file()
}

/// Show a native Windows folder picker. Blocks until the user chooses a folder
/// or cancels. Call it from a blocking task, not from the UI thread.
pub fn pick_folder(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title(title).pick_folder()
}

/// Open a folder in File Explorer. When `path` is a file, open its parent folder
/// with the file selected.
pub fn open_in_explorer(path: &Path) -> Result<(), PlatformError> {
    if !path.exists() {
        return Err(PlatformError::InvalidPath(format!(
            "path does not exist: {}",
            path.display()
        )));
    }
    let mut command = Command::new("explorer.exe");
    #[cfg(windows)]
    {
        if path.is_dir() {
            command.raw_arg(format!("\"{}\"", path.display()));
        } else {
            command.raw_arg(format!("/select,\"{}\"", path.display()));
        }
        command.spawn()?;
    }
    #[cfg(not(windows))]
    {
        let _ = &mut command;
        return Err(PlatformError::InvalidPath(
            "Explorer integration is only available on Windows".to_string(),
        ));
    }
    #[cfg(windows)]
    {
        Ok(())
    }
}

/// Open an absolute `http://` or `https://` URL in the default browser.
/// Other schemes (including `file:`, `javascript:` and shell handlers) are rejected.
pub fn open_url(url: &str) -> Result<(), PlatformError> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(PlatformError::UnsupportedUrl);
    }
    if trimmed.len() > 4096
        || trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '"' || c == '\\')
    {
        return Err(PlatformError::UnsupportedUrl);
    }
    let after_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or_default();
    let host = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if host.is_empty() {
        return Err(PlatformError::UnsupportedUrl);
    }
    // FileProtocolHandler hands http/https URLs to the user's default browser.
    Command::new("rundll32.exe")
        .arg("url.dll,FileProtocolHandler")
        .arg(trimmed)
        .spawn()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// NordVPN app helpers
// ---------------------------------------------------------------------------

/// Locate the installed NordVPN Windows app, if present.
pub fn detect_nordvpn_app() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(base) = env::var_os(var).filter(|v| !v.is_empty()) {
            candidates.push(PathBuf::from(base).join("NordVPN").join("NordVPN.exe"));
        }
    }
    if let Some(local) = env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        candidates.push(
            PathBuf::from(local)
                .join("Programs")
                .join("NordVPN")
                .join("NordVPN.exe"),
        );
    }
    candidates.push(PathBuf::from(r"C:\Program Files\NordVPN\NordVPN.exe"));
    candidates.into_iter().find(|path| path.is_file())
}

/// Start the installed NordVPN app. Does not connect or disconnect the VPN.
pub fn launch_nordvpn_app() -> Result<(), PlatformError> {
    let path = detect_nordvpn_app().ok_or(PlatformError::NordVpnNotFound)?;
    Command::new(path).spawn()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Magnet argument extraction
// ---------------------------------------------------------------------------

fn trim_wrapping_quotes(mut value: &str) -> &str {
    value = value.trim();
    loop {
        let bytes = value.as_bytes();
        if bytes.len() >= 2 {
            let first = bytes[0];
            let last = bytes[bytes.len() - 1];
            if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
                value = &value[1..value.len() - 1];
                value = value.trim();
                continue;
            }
        }
        return value;
    }
}

fn starts_with_magnet_scheme(value: &str) -> bool {
    value
        .as_bytes()
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"magnet:"))
}

fn push_magnet_candidate(raw: &str, out: &mut Vec<String>) {
    if out.len() >= MAX_LINKS_PER_CALL {
        return;
    }
    let candidate = trim_wrapping_quotes(raw);
    if candidate.is_empty() || candidate.len() > MAX_MAGNET_LEN {
        return;
    }
    if candidate
        .chars()
        .any(|c| c.is_control() || c == '\u{2028}' || c == '\u{2029}')
    {
        return;
    }
    if !starts_with_magnet_scheme(candidate) {
        return;
    }
    // The scheme is seven ASCII bytes, so byte 7 is a character boundary.
    let rest = &candidate[7..];
    if rest.len() <= 1 || !rest.starts_with('?') {
        return;
    }
    // Require at least one non-empty query pair (for example xt=urn:btih:...).
    let query = &rest[1..];
    let has_pair = query.split('&').any(|pair| {
        pair.split_once('=')
            .is_some_and(|(key, value)| !key.is_empty() && !value.is_empty())
    });
    if !has_pair {
        return;
    }
    let normalized = format!("magnet:{rest}");
    if !out.iter().any(|existing| existing == &normalized) {
        out.push(normalized);
    }
}

fn contains_following_magnet(value: &str) -> bool {
    // Look for whitespace followed by another "magnet:?" after the first scheme.
    let lower = value.to_ascii_lowercase();
    let Some(rest) = lower.get(8..) else {
        return false;
    };
    let bytes = rest.as_bytes();
    let needle = b"magnet:?";
    let mut previous_was_space = false;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index].is_ascii_whitespace() {
            previous_was_space = true;
            index += 1;
            continue;
        }
        if previous_was_space && bytes[index..].starts_with(needle) {
            return true;
        }
        previous_was_space = false;
        index += 1;
    }
    false
}

/// Extract valid `magnet:?…` links from command-line arguments or other strings.
///
/// * Surrounded quotes are removed.
/// * A whole argument that is one magnet URI is kept intact, including display
///   names that contain spaces (`&dn=My File`).
/// * Whitespace-separated magnet tokens, newline-separated lists and mixed
///   arguments (flags, file names) are supported.
/// * Duplicates are removed, the scheme is normalized to lowercase `magnet:`,
///   and over-long or malformed values are dropped.
pub fn extract_magnet_links(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    'args: for arg in args {
        if out.len() >= MAX_LINKS_PER_CALL {
            break;
        }
        let whole = trim_wrapping_quotes(arg);
        if whole.is_empty() {
            continue;
        }
        // Fast path: a single URI, possibly with spaces in &dn=.
        if whole.len() <= MAX_MAGNET_LEN
            && starts_with_magnet_scheme(whole)
            && !whole.contains(['\r', '\n'])
            && !contains_following_magnet(whole)
        {
            let before = out.len();
            push_magnet_candidate(whole, &mut out);
            if out.len() > before {
                continue 'args;
            }
        }
        // Otherwise scan lines, then whitespace-separated tokens.
        for line in whole.split(['\r', '\n']) {
            let line = trim_wrapping_quotes(line);
            if line.is_empty() {
                continue;
            }
            if starts_with_magnet_scheme(line)
                && line.len() <= MAX_MAGNET_LEN
                && !contains_following_magnet(line)
            {
                push_magnet_candidate(line, &mut out);
                continue;
            }
            for token in line.split_whitespace() {
                let token = trim_wrapping_quotes(token);
                if starts_with_magnet_scheme(token) {
                    push_magnet_candidate(token, &mut out);
                    if out.len() >= MAX_LINKS_PER_CALL {
                        break 'args;
                    }
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Formatting helpers
// ---------------------------------------------------------------------------

/// Format a byte count with binary units, for example `1.33 GiB`.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.2} {}", UNITS[unit])
}

/// Format a transfer rate, for example `10.0 MiB/s`.
pub fn format_speed(bps: u64) -> String {
    const UNITS: [&str; 6] = ["B/s", "KiB/s", "MiB/s", "GiB/s", "TiB/s", "PiB/s"];
    if bps < 1024 {
        return format!("{bps} B/s");
    }
    let mut value = bps as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// Format a remaining-time estimate. `None` is shown as the infinity symbol.
pub fn format_eta(secs: Option<u64>) -> String {
    let Some(total) = secs else {
        return "∞".to_string();
    };
    if total < 60 {
        format!("{total}s")
    } else if total < 3600 {
        let minutes = total / 60;
        let seconds = total % 60;
        if seconds == 0 {
            format!("{minutes}m")
        } else {
            format!("{minutes}m {seconds}s")
        }
    } else if total < 86_400 {
        let hours = total / 3600;
        let minutes = (total % 3600) / 60;
        if minutes == 0 {
            format!("{hours}h")
        } else {
            format!("{hours}h {minutes}m")
        }
    } else {
        let days = total / 86_400;
        let hours = (total % 86_400) / 3600;
        if hours == 0 {
            format!("{days}d")
        } else {
            format!("{days}d {hours}h")
        }
    }
}

/// Format a share ratio with two decimals. Non-finite or negative values show `0.00`.
pub fn format_ratio(ratio: f64) -> String {
    if ratio.is_finite() && ratio >= 0.0 {
        format!("{ratio:.2}")
    } else {
        "0.00".to_string()
    }
}

// ---------------------------------------------------------------------------
// Single instance
// ---------------------------------------------------------------------------

/// Result of trying to become the primary OxidBit process.
pub enum InstanceRole {
    /// This process owns the single-instance listener.
    Primary(SingleInstance),
    /// An existing OxidBit process received our magnet arguments; exit now.
    Forwarded,
}

/// A running single-instance listener. Incoming magnet links are queued until
/// [`SingleInstance::poll_forwarded`] drains them.
pub struct SingleInstance {
    queue: Arc<Mutex<VecDeque<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl SingleInstance {
    /// Bind the fixed single-instance port, or forward magnet arguments to the
    /// running instance and return [`InstanceRole::Forwarded`].
    ///
    /// Only `magnet:` arguments are forwarded. Any other arguments are ignored.
    pub fn acquire_or_forward() -> io::Result<InstanceRole> {
        let addr: SocketAddr = SINGLE_INSTANCE_ADDR
            .parse()
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))?;
        let args: Vec<String> = env::args().skip(1).collect();
        Self::acquire_or_forward_at(addr, &args)
    }

    fn acquire_or_forward_at(addr: SocketAddr, args: &[String]) -> io::Result<InstanceRole> {
        match TcpListener::bind(addr) {
            Ok(listener) => {
                listener.set_nonblocking(true)?;
                Ok(InstanceRole::Primary(Self::start_listener(listener)?))
            }
            Err(bind_err) => match forward_to(addr, args) {
                Ok(()) => Ok(InstanceRole::Forwarded),
                Err(forward_err) => Err(io::Error::new(
                    forward_err.kind(),
                    format!(
                        "could not bind {addr} ({bind_err}) and could not reach an existing instance ({forward_err})"
                    ),
                )),
            },
        }
    }

    fn start_listener(listener: TcpListener) -> io::Result<Self> {
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_queue = Arc::clone(&queue);
        let thread_stop = Arc::clone(&stop);
        let handle = thread::Builder::new()
            .name("oxidbit-single-instance".to_string())
            .spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _peer)) => {
                            handle_connection(stream, &thread_queue);
                        }
                        Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(25));
                        }
                        Err(_) => {
                            thread::sleep(Duration::from_millis(50));
                        }
                    }
                }
            })?;
        Ok(Self {
            queue,
            stop,
            thread: Some(handle),
        })
    }

    /// Drain magnet links forwarded by other OxidBit launches since the last poll.
    pub fn poll_forwarded(&self) -> Vec<String> {
        let mut queue = match self.queue.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        queue.drain(..).collect()
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn forwarded_torrent_path(value: &str) -> Option<String> {
    let trimmed = trim_wrapping_quotes(value);
    if trimmed.is_empty() || trimmed.len() > 4096 || trimmed.contains(['\r', '\n']) {
        return None;
    }
    if !trimmed.to_ascii_lowercase().ends_with(".torrent") {
        return None;
    }
    let path = Path::new(trimmed);
    if path.is_file() {
        Some(path.to_string_lossy().into_owned())
    } else {
        None
    }
}

/// Arguments to forward to the running instance: magnet links plus existing
/// `.torrent` files (used when Windows opens a `.torrent` file with OxidBit).
fn forwarded_inputs(args: &[String]) -> Vec<String> {
    let mut out = extract_magnet_links(args);
    for arg in args {
        if out.len() >= MAX_LINKS_PER_CALL {
            break;
        }
        if let Some(path) = forwarded_torrent_path(arg) {
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

fn handle_connection(stream: TcpStream, queue: &Arc<Mutex<VecDeque<String>>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    // Bound the bytes a local client can make us read per connection.
    let reader = BufReader::new(stream.take(MAX_FORWARD_BYTES));
    for line in reader.lines() {
        let Ok(line) = line else {
            break;
        };
        let mut items = extract_magnet_links(std::slice::from_ref(&line));
        if items.is_empty() {
            if let Some(path) = forwarded_torrent_path(&line) {
                items.push(path);
            }
        }
        if items.is_empty() {
            continue;
        }
        let Ok(mut queue) = queue.lock() else {
            break;
        };
        for item in items {
            if queue.len() < MAX_QUEUED_LINKS {
                queue.push_back(item);
            }
        }
    }
}

fn forward_to(addr: SocketAddr, args: &[String]) -> io::Result<()> {
    let items = forwarded_inputs(args);
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(800))?;
    stream.set_write_timeout(Some(Duration::from_millis(800)))?;
    for item in items {
        stream.write_all(item.as_bytes())?;
        stream.write_all(b"\n")?;
    }
    stream.flush()?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    Ok(())
}

// ---------------------------------------------------------------------------
// Misc helpers
// ---------------------------------------------------------------------------

fn hidden_command(program: &str) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    const HASH_A: &str = "0123456789abcdef0123456789abcdef01234567";
    const HASH_B: &str = "fedcba9876543210fedcba9876543210fedcba98";
    const HASH_C: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn temp_test_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        env::temp_dir().join(format!(
            "oxidbit-platform-{tag}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn formats_bytes() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(1024), "1.00 KiB");
        assert_eq!(format_bytes(1536), "1.50 KiB");
        assert_eq!(format_bytes(1024 * 1024), "1.00 MiB");
        assert_eq!(format_bytes(5 * 1024 * 1024 * 1024), "5.00 GiB");
        assert_eq!(format_bytes(2 * 1024_u64.pow(4)), "2.00 TiB");
        assert_eq!(format_bytes(3 * 1024_u64.pow(5)), "3.00 PiB");
    }

    #[test]
    fn formats_speeds() {
        assert_eq!(format_speed(0), "0 B/s");
        assert_eq!(format_speed(1023), "1023 B/s");
        assert_eq!(format_speed(1024), "1.0 KiB/s");
        assert_eq!(format_speed(10 * 1024 * 1024), "10.0 MiB/s");
        assert_eq!(format_speed(3 * 1024_u64.pow(3)), "3.0 GiB/s");
    }

    #[test]
    fn formats_eta() {
        assert_eq!(format_eta(None), "∞");
        assert_eq!(format_eta(Some(0)), "0s");
        assert_eq!(format_eta(Some(59)), "59s");
        assert_eq!(format_eta(Some(60)), "1m");
        assert_eq!(format_eta(Some(66)), "1m 6s");
        assert_eq!(format_eta(Some(3600)), "1h");
        assert_eq!(format_eta(Some(3660)), "1h 1m");
        assert_eq!(format_eta(Some(86_400)), "1d");
        assert_eq!(format_eta(Some(90_000)), "1d 1h");
    }

    #[test]
    fn formats_ratio() {
        assert_eq!(format_ratio(0.42), "0.42");
        assert_eq!(format_ratio(5.0), "5.00");
        assert_eq!(format_ratio(0.0), "0.00");
        assert_eq!(format_ratio(-1.0), "0.00");
        assert_eq!(format_ratio(f64::NAN), "0.00");
        assert_eq!(format_ratio(f64::INFINITY), "0.00");
    }

    #[test]
    fn extracts_magnets_from_mixed_arguments() {
        let link_a = format!("magnet:?xt=urn:btih:{HASH_A}");
        let link_b = format!("magnet:?xt=urn:btih:{HASH_B}");
        let args = vec![
            "--minimized".to_string(),
            format!("\"{link_a}\""),
            format!("MAGNET:?xt=urn:btih:{HASH_B}"),
            "magnet:?".to_string(),
            "magnet:?xt=".to_string(),
            "hello".to_string(),
            "magnet:?xt=".to_string(),
            link_a.clone(),
        ];
        assert_eq!(extract_magnet_links(&args), vec![link_a, link_b]);
    }

    #[test]
    fn keeps_spaces_in_display_name() {
        let link = format!("magnet:?xt=urn:btih:{HASH_A}&dn=My Big File");
        let args = vec![format!("\"{link}\"")];
        assert_eq!(extract_magnet_links(&args), vec![link]);
    }

    #[test]
    fn extracts_multiple_magnets_in_one_string() {
        let link_a = format!("magnet:?xt=urn:btih:{HASH_A}");
        let link_b = format!("magnet:?xt=urn:btih:{HASH_B}");
        let combined = format!("{link_a} {link_b}");
        let args = vec![combined];
        assert_eq!(
            extract_magnet_links(&args),
            vec![link_a.clone(), link_b.clone()]
        );

        let newline = format!("{link_a}&dn=First File\n{link_b}&dn=Second File");
        assert_eq!(
            extract_magnet_links(&[newline]),
            vec![
                format!("{link_a}&dn=First File"),
                format!("{link_b}&dn=Second File")
            ]
        );
    }

    #[test]
    fn ignores_non_ascii_arguments_without_panicking() {
        let args = vec![
            "mägnet:?xt=1".to_string(),
            "éééééééééé".to_string(),
            "магнит:?xt=1".to_string(),
            format!("prefix-éééééééééé magnet:?xt=urn:btih:{HASH_A}"),
        ];
        assert_eq!(
            extract_magnet_links(&args),
            vec![format!("magnet:?xt=urn:btih:{HASH_A}")]
        );
    }

    #[test]
    fn rejects_oversized_and_control_character_magnets() {
        let big = format!(
            "magnet:?xt=urn:btih:{HASH_A}&dn={}",
            "x".repeat(MAX_MAGNET_LEN)
        );
        assert!(extract_magnet_links(&[big]).is_empty());

        let with_control = format!("magnet:?xt=urn:btih:{HASH_A}\u{0007}");
        assert!(extract_magnet_links(&[with_control]).is_empty());

        let no_query = "magnet:".to_string();
        assert!(extract_magnet_links(&[no_query]).is_empty());
        let empty_value = "magnet:?xt=".to_string();
        assert!(extract_magnet_links(&[empty_value]).is_empty());
        let empty_key = "magnet:?=value".to_string();
        assert!(extract_magnet_links(&[empty_key]).is_empty());
    }

    #[test]
    fn deduplicates_magnets_with_mixed_scheme_case() {
        let args = vec![
            format!("magnet:?xt=urn:btih:{HASH_A}"),
            format!("MAGNET:?xt=urn:btih:{HASH_A}"),
            format!("magnet:?xt=urn:btih:{HASH_B}"),
            format!("magnet:?xt=urn:btih:{HASH_A}"),
        ];
        let links = extract_magnet_links(&args);
        assert_eq!(
            links,
            vec![
                format!("magnet:?xt=urn:btih:{HASH_A}"),
                format!("magnet:?xt=urn:btih:{HASH_B}")
            ]
        );
    }

    #[test]
    fn app_paths_are_under_oxidbit() {
        let config = config_dir();
        assert_eq!(config.file_name().and_then(|n| n.to_str()), Some("OxidBit"));
        if env::var_os("APPDATA").is_some() {
            assert_eq!(
                config
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str()),
                Some("Roaming")
            );
        }

        let data = data_dir();
        assert_eq!(data.file_name().and_then(|n| n.to_str()), Some("OxidBit"));
        if env::var_os("LOCALAPPDATA").is_some() {
            assert_eq!(
                data.parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str()),
                Some("Local")
            );
        }

        let downloads = default_download_dir();
        assert_eq!(
            downloads.file_name().and_then(|n| n.to_str()),
            Some("OxidBit")
        );
        assert_eq!(
            downloads
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str()),
            Some("Downloads")
        );
    }

    #[test]
    fn ensure_dir_creates_nested_folders_in_temp() {
        let root = temp_test_dir("ensure-dir");
        let nested = root.join("a").join("b");
        ensure_dir(&nested).expect("create nested temp dirs");
        assert!(nested.is_dir());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_invalid_open_inputs_without_launching_anything() {
        for url in [
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "ftp://example.com/file",
            "https://example.com/has space",
            "http://",
            "mailto:user@example.com",
        ] {
            assert!(
                matches!(open_url(url), Err(PlatformError::UnsupportedUrl)),
                "URL should be rejected: {url}"
            );
        }
        let missing = temp_test_dir("missing-path").join("nope");
        assert!(matches!(
            open_in_explorer(&missing),
            Err(PlatformError::InvalidPath(_))
        ));
    }

    #[test]
    fn registration_validates_paths_before_touching_registry() {
        // These calls must fail on validation and never reach the registry.
        let relative = Path::new("oxidbit.exe");
        assert!(matches!(
            register_magnet_protocol(relative),
            Err(PlatformError::InvalidPath(_))
        ));
        let missing = temp_test_dir("no-exe").join("oxidbit.exe");
        assert!(matches!(
            register_magnet_protocol(&missing),
            Err(PlatformError::InvalidPath(_))
        ));
        assert!(matches!(
            register_torrent_file(&missing),
            Err(PlatformError::InvalidPath(_))
        ));
        assert!(!is_magnet_protocol_registered(Some(&missing)));
        assert!(!is_torrent_file_registered(Some(&missing)));
    }

    #[test]
    fn torrent_progid_helpers_match_only_our_progid() {
        assert_eq!(OPEN_WITH_PROGIDS_SUBKEY, "OpenWithProgids");
        assert!(is_our_torrent_progid("OxidBit.torrent"));
        assert!(is_our_torrent_progid("oxidbit.TORRENT"));
        assert!(!is_our_torrent_progid(""));
        assert!(!is_our_torrent_progid("Other.torrent"));

        let value = open_with_progid_value();
        assert!(value.bytes.is_empty());
        assert!(matches!(value.vtype, RegType::REG_NONE));
    }

    #[test]
    fn command_matching_normalizes_case_and_separators() {
        let exe = Path::new(r"C:\Apps\OxidBit\oxidbit.exe");
        let command = r#""C:\Apps\OxidBit\oxidbit.exe" "%1""#;
        assert!(command_contains_exe(command, Some(exe)));
        assert!(command_contains_exe(
            r#""c:/apps/oxidbit/OXIDBIT.EXE" "%1""#,
            Some(exe)
        ));
        assert!(command_contains_exe(command, None));
        assert!(!command_contains_exe(
            r#""C:\OtherApp\other.exe" "%1""#,
            None
        ));
        assert!(!command_contains_exe("", None));
    }

    #[test]
    fn single_instance_forwards_only_magnets() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral listener");
        listener.set_nonblocking(true).expect("set nonblocking");
        let addr = listener.local_addr().expect("local addr");
        let primary = SingleInstance::start_listener(listener).expect("start listener thread");

        let link_a = format!("magnet:?xt=urn:btih:{HASH_A}&dn=First File");
        let link_b = format!("magnet:?xt=urn:btih:{HASH_B}");
        let args = vec![
            "--minimized".to_string(),
            "C:\\some\\file.torrent".to_string(),
            link_a.clone(),
            link_b.clone(),
            "not-a-magnet".to_string(),
        ];
        forward_to(addr, &args).expect("forward magnets");

        let mut received = Vec::new();
        for _ in 0..80 {
            received.extend(primary.poll_forwarded());
            if received.len() >= 2 {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(received, vec![link_a, link_b]);

        // A raw local client may send many lines; only valid magnet lines survive.
        let mut stream = TcpStream::connect(addr).expect("connect raw");
        let link_c = format!("magnet:?xt=urn:btih:{HASH_C}");
        let payload = format!(
            "hello world\n{link_c}\nmagnet:?\n{}",
            "x".repeat(MAX_MAGNET_LEN + 10)
        );
        stream.write_all(payload.as_bytes()).expect("write raw");
        stream.flush().expect("flush raw");
        let _ = stream.shutdown(std::net::Shutdown::Write);

        let mut raw_received = Vec::new();
        for _ in 0..80 {
            raw_received.extend(primary.poll_forwarded());
            if !raw_received.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(raw_received, vec![link_c]);
        assert!(primary.poll_forwarded().is_empty());
    }

    #[test]
    fn single_instance_forwards_existing_torrent_files() {
        let dir = temp_test_dir("forward-torrent");
        fs::create_dir_all(&dir).expect("create temp dir");
        let torrent = dir.join("sample.torrent");
        fs::write(&torrent, b"d4:infod4:name4:testee").expect("write torrent");

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral listener");
        listener.set_nonblocking(true).expect("set nonblocking");
        let addr = listener.local_addr().expect("local addr");
        let primary = SingleInstance::start_listener(listener).expect("start listener thread");

        let link = format!("magnet:?xt=urn:btih:{HASH_A}");
        let args = vec![
            torrent.to_string_lossy().into_owned(),
            link.clone(),
            dir.join("missing.torrent").to_string_lossy().into_owned(),
        ];
        forward_to(addr, &args).expect("forward inputs");

        let mut received = Vec::new();
        for _ in 0..80 {
            received.extend(primary.poll_forwarded());
            if received.len() >= 2 {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(received, vec![link, torrent.to_string_lossy().into_owned()]);
        let _ = fs::remove_dir_all(&dir);
    }
}
