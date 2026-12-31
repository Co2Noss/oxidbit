//! Platform integration for OxidBit (Windows, macOS and Linux).
//!
//! This crate keeps all operating-system specific glue in one place:
//!
//! * App paths: on Windows `%APPDATA%\OxidBit` and `%LOCALAPPDATA%\OxidBit`; on
//!   macOS `~/Library/Application Support/OxidBit`; on Linux
//!   `$XDG_CONFIG_HOME/oxidbit` and `$XDG_DATA_HOME/oxidbit` (with
//!   `~/.config/oxidbit` and `~/.local/share/oxidbit` fallbacks). Downloads
//!   default to `Downloads/OxidBit` in the user's home folder on every platform.
//! * Shell registration for `magnet:` links and `.torrent` files: the current
//!   user's registry on Windows (`HKCU\Software\Classes`), and an
//!   `oxidbit.desktop` entry plus `xdg-mime default` on Linux. On macOS the app
//!   bundle's `Info.plist` owns those handlers, so the register calls return an
//!   error. Registration is never automatic; the app or a script calls it
//!   explicitly.
//! * Native file/folder pickers, folder and URL launching, NordVPN detection.
//! * Small pure helpers: magnet argument extraction and human-readable
//!   byte/speed/ETA/ratio formatting.
//! * A single-instance guard: a local forwarder on `127.0.0.1:47823` sends
//!   `magnet:` links and existing `.torrent` file paths from later launches to the
//!   primary process. On Windows a named mutex (`Global\OxidBit.SingleInstance`,
//!   with a `Local\OxidBit.SingleInstance` fallback) makes startup race-safe, new
//!   builds answer a short handshake, and a second launch restores the primary
//!   window. On other platforms the listener bind on that port is the lock.
//!
//! Registry helpers touch only `HKEY_CURRENT_USER\Software\Classes`. They mark
//! the keys they create with `OxidBitOwned = "1"` so unregistering never removes
//! a handler that belongs to another application. The Linux desktop entry uses
//! `X-OxidBit-Owned=true` for the same reason.

mod startup;
mod tray;

pub use startup::set_start_with_windows;
pub use tray::{TrayIcon, TrayOptions};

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
#[cfg(windows)]
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_PRIVILEGE_NOT_HELD, HANDLE, HWND,
    LPARAM, SetLastError,
};
#[cfg(windows)]
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, BringWindowToTop, EnumWindows, GetWindow,
    GetWindowThreadProcessId, GW_OWNER, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
    SW_RESTORE, SW_SHOW,
};

use thiserror::Error;
#[cfg(windows)]
use winreg::RegKey;
#[cfg(windows)]
use winreg::RegValue;
#[cfg(windows)]
use winreg::enums::RegType;
#[cfg(windows)]
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};

/// Local TCP port used to forward magnet links to an already running OxidBit.
pub const SINGLE_INSTANCE_PORT: u16 = 47823;

const SINGLE_INSTANCE_ADDR: &str = "127.0.0.1:47823";

/// Machine-wide named mutex that makes GUI startup race-safe and exclusive.
const SINGLE_INSTANCE_MUTEX: &str = "Global\\OxidBit.SingleInstance";
/// Session-local fallback used only when Windows denies the global name
/// (for example, a locked-down account without global-object access).
#[cfg(windows)]
const SINGLE_INSTANCE_MUTEX_SESSION: &str = "Local\\OxidBit.SingleInstance";

#[cfg(windows)]
const MAGNET_KEY: &str = r"Software\Classes\magnet";
#[cfg(windows)]
const TORRENT_EXT_KEY: &str = r"Software\Classes\.torrent";
#[cfg(windows)]
const TORRENT_PROGID: &str = "OxidBit.torrent";
#[cfg(windows)]
const TORRENT_PROGID_KEY: &str = r"Software\Classes\OxidBit.torrent";
#[cfg(windows)]
const OPEN_WITH_PROGIDS_SUBKEY: &str = "OpenWithProgids";
#[cfg(windows)]
const OWNED_VALUE: &str = "OxidBitOwned";

const MAX_MAGNET_LEN: usize = 8 * 1024;
const MAX_LINKS_PER_CALL: usize = 32;
const MAX_QUEUED_LINKS: usize = 256;
const MAX_FORWARD_BYTES: u64 = 64 * 1024;

/// First line a new build sends before its forwarded magnet/torrent lines.
const FORWARD_HELLO_LINE: &str = "OXIDBIT-FORWARD/1";
/// Reply from a new-build listener; older OxidBit builds send nothing.
const FORWARD_READY_LINE: &str = "OXIDBIT-READY/1";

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
    #[error("not supported on this platform: {0}")]
    Unsupported(String),
}

// ---------------------------------------------------------------------------
// Paths and elevation
// ---------------------------------------------------------------------------

/// Config folder (settings, trackers, logs). Not created by this function.
///
/// * Windows: `%APPDATA%\OxidBit`
/// * macOS: `~/Library/Application Support/OxidBit`
/// * Linux and other Unix: `$XDG_CONFIG_HOME/oxidbit`, else
///   `~/.config/oxidbit`
/// * No home folder: `.oxidbit/config`
pub fn config_dir() -> PathBuf {
    #[cfg(windows)]
    {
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
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("OxidBit");
        }
        PathBuf::from(".oxidbit").join("config")
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        if let Some(xdg) = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(xdg).join("oxidbit");
        }
        if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home).join(".config").join("oxidbit");
        }
        PathBuf::from(".oxidbit").join("config")
    }
}

/// Data folder (runtime files, session state). Not created by this function.
///
/// * Windows: `%LOCALAPPDATA%\OxidBit`
/// * macOS: `~/Library/Application Support/OxidBit`
/// * Linux and other Unix: `$XDG_DATA_HOME/oxidbit`, else
///   `~/.local/share/oxidbit`
/// * No home folder: `.oxidbit/data`
pub fn data_dir() -> PathBuf {
    #[cfg(windows)]
    {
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
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("OxidBit");
        }
        PathBuf::from(".oxidbit").join("data")
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        if let Some(xdg) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(xdg).join("oxidbit");
        }
        if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("oxidbit");
        }
        PathBuf::from(".oxidbit").join("data")
    }
}

/// Default download folder (`Downloads/OxidBit` in the user's home folder on
/// every platform). Not created by this function.
pub fn default_download_dir() -> PathBuf {
    let home = env::var_os("USERPROFILE")
        .filter(|v| !v.is_empty())
        .or_else(|| env::var_os("HOME").filter(|v| !v.is_empty()));
    if let Some(home) = home {
        return PathBuf::from(home).join("Downloads").join("OxidBit");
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
    *CACHE.get_or_init(is_elevated_native)
}

#[cfg(windows)]
fn is_elevated_native() -> bool {
    // Use the process token directly (TokenElevation); no PowerShell helper.
    // SAFETY: handles and the output struct are valid for the duration of the calls.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut returned = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut TOKEN_ELEVATION as *mut std::ffi::c_void,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

#[cfg(unix)]
fn is_elevated_native() -> bool {
    // SAFETY: geteuid has no preconditions and is always available on Unix.
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    unsafe { geteuid() == 0 }
}

#[cfg(not(any(windows, unix)))]
fn is_elevated_native() -> bool {
    false
}

/// Attach this process to the console of the process that started it.
///
/// The release Windows build uses the GUI subsystem, so it has no console of
/// its own. CLI modes (`--help`, `--version`, `--smoke`, `--check-vpn`) call
/// this first so their output goes to the terminal that launched them.
/// Returns `true` when the process is attached to a console afterwards.
#[cfg(windows)]
pub fn attach_parent_console() -> bool {
    #[cfg(not(debug_assertions))]
    {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileType,
            OPEN_EXISTING,
        };
        use windows_sys::Win32::System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
            SetStdHandle,
        };
        const FILE_TYPE_UNKNOWN: u32 = 0;
        // SAFETY: the handle checks only read process state. Closing the console
        // handle is left to process exit.
        unsafe {
            // A redirected stdout (pipe or file, for example from CI) is already
            // usable. Keep it instead of replacing it with the parent console.
            let existing = GetStdHandle(STD_OUTPUT_HANDLE);
            if !existing.is_null()
                && existing != INVALID_HANDLE_VALUE
                && GetFileType(existing) != FILE_TYPE_UNKNOWN
            {
                return true;
            }
            if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                return false;
            }
            let name: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
            let handle = CreateFileW(
                name.as_ptr(),
                FILE_GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                SetStdHandle(STD_OUTPUT_HANDLE, handle);
                SetStdHandle(STD_ERROR_HANDLE, handle);
            }
            true
        }
    }
    #[cfg(debug_assertions)]
    {
        // Debug builds keep the console subsystem and already have a console.
        false
    }
}

/// No-op on non-Windows platforms: GUI launch from a terminal keeps its console.
#[cfg(not(windows))]
pub fn attach_parent_console() -> bool {
    false
}

// ---------------------------------------------------------------------------
// Shell integration: magnet: protocol and .torrent files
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

#[cfg(windows)]
fn open_command(exe: &str) -> String {
    format!("\"{exe}\" \"%1\"")
}

#[cfg(windows)]
fn icon_command(exe: &str) -> String {
    format!("\"{exe}\",0")
}

#[cfg(windows)]
fn read_reg_string(key_path: &str, value_name: &str) -> Option<String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu.open_subkey_with_flags(key_path, KEY_READ).ok()?;
    key.get_value::<String, _>(value_name).ok()
}

#[cfg(windows)]
fn is_not_found(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::NotFound || err.raw_os_error() == Some(2)
}

/// Delete `key_path` only when it carries the `OxidBitOwned` marker and its
/// open command still points at OxidBit. A stale marker left after another
/// application took the association must not remove that application's key.
/// Returns `true` when a key was deleted.
#[cfg(windows)]
fn delete_owned_key(key_path: &str) -> Result<bool, PlatformError> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match hkcu.open_subkey_with_flags(key_path, KEY_READ) {
        Ok(key) => {
            let owned = key.get_value::<String, _>(OWNED_VALUE).ok().as_deref() == Some("1");
            let command = key.get_value::<String, _>(r"shell\open\command").ok();
            drop(key);
            let points_at_oxidbit = command
                .as_deref()
                .map(|cmd| command_contains_exe(cmd, None))
                .unwrap_or(true);
            if owned && points_at_oxidbit {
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

#[cfg(windows)]
fn read_progid_command(progid_key: &str) -> Option<String> {
    read_reg_string(&format!(r"{progid_key}\shell\open\command"), "")
}

#[cfg(windows)]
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
#[cfg(windows)]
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
#[cfg(windows)]
pub fn unregister_magnet_protocol() -> Result<(), PlatformError> {
    let _ = delete_owned_key(MAGNET_KEY)?;
    Ok(())
}

/// Check whether the current user's `magnet:` handler points at OxidBit.
///
/// When `exe_path` is given, the registered command must point at that exact
/// executable. When it is `None`, any command mentioning `oxidbit` counts.
#[cfg(windows)]
pub fn is_magnet_protocol_registered(exe_path: Option<&Path>) -> bool {
    match read_progid_command(MAGNET_KEY) {
        Some(command) => command_contains_exe(&command, exe_path),
        None => false,
    }
}

#[cfg(windows)]
fn is_our_torrent_progid(value: &str) -> bool {
    value.eq_ignore_ascii_case(TORRENT_PROGID)
}

/// Empty `REG_NONE` value that marks our ProgID in `OpenWithProgids`.
#[cfg(windows)]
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
#[cfg(windows)]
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
#[cfg(windows)]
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
#[cfg(windows)]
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
// Shell integration on non-Windows platforms
// ---------------------------------------------------------------------------

/// Per-user XDG desktop entry helpers (Linux).
///
/// One `oxidbit.desktop` entry declares both the `magnet:` scheme and
/// `.torrent` MIME type. It is written under `$XDG_DATA_HOME/applications`
/// (default `~/.local/share/applications`) and carries `X-OxidBit-Owned=true`
/// so unregistering never removes a desktop file that OxidBit did not write.
/// Because both handlers share the entry, unregistering either one removes
/// the shared entry.
#[cfg(target_os = "linux")]
mod xdg {
    use super::*;

    const DESKTOP_FILE_NAME: &str = "oxidbit.desktop";
    const OWNED_MARKER: &str = "X-OxidBit-Owned=true";
    pub(super) const MAGNET_MIME: &str = "x-scheme-handler/magnet";
    pub(super) const TORRENT_MIME: &str = "application/x-bittorrent";

    pub(super) fn desktop_path() -> PathBuf {
        let data = if let Some(dir) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            PathBuf::from(dir)
        } else if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
            PathBuf::from(home).join(".local").join("share")
        } else {
            PathBuf::from(".local").join("share")
        };
        data.join("applications").join(DESKTOP_FILE_NAME)
    }

    /// Quote an executable path for a desktop entry `Exec=` line.
    fn exec_quote(exe: &str) -> String {
        // Desktop Entry spec: inside double quotes escape `"`, `` ` ``, `$` and
        // `\`. Field codes start with `%`, so a literal percent sign is doubled.
        let escaped = exe
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('`', "\\`")
            .replace('$', "\\$")
            .replace('%', "%%");
        format!("\"{escaped}\"")
    }

    fn desktop_entry(exe: &str) -> String {
        format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Version=1.0\n\
             Name=OxidBit\n\
             Comment=Fast Rust BitTorrent client\n\
             Exec={} %U\n\
             Terminal=false\n\
             Categories=Network;FileTransfer;P2P;\n\
             MimeType={MAGNET_MIME};{TORRENT_MIME};\n\
             {OWNED_MARKER}\n",
            exec_quote(exe)
        )
    }

    fn is_owned(content: &str) -> bool {
        content.lines().any(|line| line.trim() == OWNED_MARKER)
    }

    /// Write the per-user desktop entry for OxidBit.
    pub(super) fn write_desktop_entry(exe_path: &Path) -> Result<(), PlatformError> {
        let exe = validate_exe(exe_path)?;
        let path = desktop_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, desktop_entry(&exe))?;
        Ok(())
    }

    /// Ask `xdg-mime` to make `oxidbit.desktop` the default handler for `mime`.
    pub(super) fn set_default(mime: &str) -> Result<(), PlatformError> {
        match Command::new("xdg-mime")
            .args(["default", DESKTOP_FILE_NAME, mime])
            .output()
        {
            Ok(out) if out.status.success() => Ok(()),
            Ok(out) => Err(PlatformError::Unsupported(format!(
                "xdg-mime could not set the {mime} handler: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))),
            Err(err) => Err(PlatformError::Unsupported(format!(
                "xdg-mime is needed to register file handlers on Linux: {err}"
            ))),
        }
    }

    /// Remove the desktop entry only when OxidBit wrote it.
    pub(super) fn remove_owned_desktop_entry() -> Result<(), PlatformError> {
        let path = desktop_path();
        match fs::read_to_string(&path) {
            Ok(content) => {
                if is_owned(&content) {
                    match fs::remove_file(&path) {
                        Ok(()) => {}
                        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                        Err(err) => return Err(err.into()),
                    }
                }
                Ok(())
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.into()),
        }
    }

    /// True when the desktop entry is ours and `xdg-mime` selects it for `mime`.
    pub(super) fn is_registered(mime: &str, exe_path: Option<&Path>) -> bool {
        let Ok(content) = fs::read_to_string(desktop_path()) else {
            return false;
        };
        if !is_owned(&content) {
            return false;
        }
        let Some(exec) = content.lines().find_map(|line| line.strip_prefix("Exec=")) else {
            return false;
        };
        let exe_ok = match exe_path {
            Some(path) => {
                let exe = path.to_string_lossy();
                let escaped = exe
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('`', "\\`")
                    .replace('$', "\\$")
                    .replace('%', "%%");
                exec.contains(&format!("\"{escaped}\""))
            }
            None => exec.to_ascii_lowercase().contains("oxidbit"),
        };
        if !exe_ok {
            return false;
        }
        match Command::new("xdg-mime")
            .args(["query", "default", mime])
            .output()
        {
            Ok(out) if out.status.success() => {
                String::from_utf8_lossy(&out.stdout).trim() == DESKTOP_FILE_NAME
            }
            _ => false,
        }
    }
}

#[cfg(target_os = "macos")]
fn handlers_not_supported() -> PlatformError {
    PlatformError::Unsupported(
        "magnet: and .torrent handlers are set by the app bundle Info.plist on macOS; \
         the app cannot register them at runtime"
            .to_string(),
    )
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn handlers_not_supported() -> PlatformError {
    PlatformError::Unsupported("file handler registration is not available on this platform".to_string())
}

/// Register OxidBit as the current user's handler for `magnet:` links.
///
/// Linux: writes `~/.local/share/applications/oxidbit.desktop` (or under
/// `$XDG_DATA_HOME`), marked `X-OxidBit-Owned=true`, and runs
/// `xdg-mime default`. macOS and other platforms return an `Unsupported`
/// error because the app cannot change the handler at runtime.
#[cfg(not(windows))]
pub fn register_magnet_protocol(exe_path: &Path) -> Result<(), PlatformError> {
    #[cfg(target_os = "linux")]
    {
        xdg::write_desktop_entry(exe_path)?;
        xdg::set_default(xdg::MAGNET_MIME)
    }
    #[cfg(not(target_os = "linux"))]
    {
        validate_exe(exe_path)?;
        Err(handlers_not_supported())
    }
}

/// Remove OxidBit's `magnet:` handler, but only if OxidBit registered it.
///
/// Linux: removes the owned `oxidbit.desktop` entry (never a foreign file).
/// Other non-Windows platforms have nothing to remove and return `Ok(())`.
#[cfg(not(windows))]
pub fn unregister_magnet_protocol() -> Result<(), PlatformError> {
    #[cfg(target_os = "linux")]
    {
        xdg::remove_owned_desktop_entry()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(())
    }
}

/// Check whether `magnet:` links are currently handled by OxidBit.
/// Non-Windows platforms only report `true` on Linux.
#[cfg(not(windows))]
pub fn is_magnet_protocol_registered(exe_path: Option<&Path>) -> bool {
    #[cfg(target_os = "linux")]
    {
        xdg::is_registered(xdg::MAGNET_MIME, exe_path)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = exe_path;
        false
    }
}

/// Register OxidBit as the current user's handler for `.torrent` files.
/// See [`register_magnet_protocol`] for the Linux desktop entry details.
#[cfg(not(windows))]
pub fn register_torrent_file(exe_path: &Path) -> Result<(), PlatformError> {
    #[cfg(target_os = "linux")]
    {
        xdg::write_desktop_entry(exe_path)?;
        xdg::set_default(xdg::TORRENT_MIME)
    }
    #[cfg(not(target_os = "linux"))]
    {
        validate_exe(exe_path)?;
        Err(handlers_not_supported())
    }
}

/// Remove OxidBit's `.torrent` handler, but only if OxidBit registered it.
#[cfg(not(windows))]
pub fn unregister_torrent_file() -> Result<(), PlatformError> {
    #[cfg(target_os = "linux")]
    {
        xdg::remove_owned_desktop_entry()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(())
    }
}

/// Check whether `.torrent` files are currently associated with OxidBit.
/// Non-Windows platforms only report `true` on Linux.
#[cfg(not(windows))]
pub fn is_torrent_file_registered(exe_path: Option<&Path>) -> bool {
    #[cfg(target_os = "linux")]
    {
        xdg::is_registered(xdg::TORRENT_MIME, exe_path)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = exe_path;
        false
    }
}

// ---------------------------------------------------------------------------
// Native dialogs and shell launching
// ---------------------------------------------------------------------------

/// Show a native open-file dialog. Blocks until the user chooses a file or
/// cancels. Call it from a blocking task, not from the UI thread.
pub fn pick_file(patterns: &[(&str, &[&str])], title: &str) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    for (label, extensions) in patterns {
        dialog = dialog.add_filter(*label, extensions);
    }
    dialog.pick_file()
}

/// Show a native folder picker. Blocks until the user chooses a folder or
/// cancels. Call it from a blocking task, not from the UI thread.
pub fn pick_folder(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title(title).pick_folder()
}

/// Open a folder in the system file manager. When `path` is a file, open its
/// parent folder (Windows also selects the file in Explorer).
pub fn open_in_explorer(path: &Path) -> Result<(), PlatformError> {
    if !path.exists() {
        return Err(PlatformError::InvalidPath(format!(
            "path does not exist: {}",
            path.display()
        )));
    }
    #[cfg(windows)]
    {
        let mut command = Command::new("explorer.exe");
        if path.is_dir() {
            command.raw_arg(format!("\"{}\"", path.display()));
        } else {
            command.raw_arg(format!("/select,\"{}\"", path.display()));
        }
        command.spawn()?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "android")))]
    {
        let target = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent().map(Path::to_path_buf).unwrap_or_else(|| path.to_path_buf())
        };
        let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        Command::new(opener).arg(target).spawn()?;
        Ok(())
    }
    #[cfg(not(any(windows, unix)))]
    {
        Err(PlatformError::Unsupported(
            "opening folders is not available on this platform".to_string(),
        ))
    }
    #[cfg(target_os = "android")]
    {
        Err(PlatformError::Unsupported(
            "opening folders is not available on Android".to_string(),
        ))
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
    #[cfg(windows)]
    {
        // FileProtocolHandler hands http/https URLs to the user's default browser.
        Command::new("rundll32.exe")
            .arg("url.dll,FileProtocolHandler")
            .arg(trimmed)
            .spawn()?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "android")))]
    {
        let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        Command::new(opener).arg(trimmed).spawn()?;
        Ok(())
    }
    #[cfg(not(any(windows, unix)))]
    {
        Err(PlatformError::Unsupported(
            "opening URLs is not available on this platform".to_string(),
        ))
    }
    #[cfg(target_os = "android")]
    {
        Err(PlatformError::Unsupported(
            "opening URLs is not available on Android".to_string(),
        ))
    }
}

// ---------------------------------------------------------------------------
// NordVPN app helpers
// ---------------------------------------------------------------------------

/// Locate the installed NordVPN app, if present.
///
/// * Windows: `%ProgramFiles%\NordVPN\NordVPN.exe` and the per-user install.
/// * macOS: `/Applications/NordVPN.app` or `~/Applications/NordVPN.app`.
/// * Linux: the official `nordvpn` CLI in `/usr/bin`, `/snap/bin` or
///   `/usr/local/bin` (NordVPN for Linux has no GUI executable).
pub fn detect_nordvpn_app() -> Option<PathBuf> {
    #[cfg(windows)]
    {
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
    #[cfg(target_os = "macos")]
    {
        let mut candidates = vec![PathBuf::from("/Applications/NordVPN.app")];
        if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
            candidates.push(PathBuf::from(home).join("Applications").join("NordVPN.app"));
        }
        candidates.into_iter().find(|path| path.is_dir())
    }
    #[cfg(target_os = "linux")]
    {
        ["/usr/bin/nordvpn", "/snap/bin/nordvpn", "/usr/local/bin/nordvpn"]
            .into_iter()
            .map(PathBuf::from)
            .find(|path| path.is_file())
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

/// Start the installed NordVPN app. Does not connect or disconnect the VPN.
///
/// * Windows: launches `NordVPN.exe`.
/// * macOS: opens the `NordVPN` application.
/// * Linux: returns an error that explains NordVPN for Linux is a CLI app, so
///   the user must start it from their app menu or run `nordvpn connect`.
pub fn launch_nordvpn_app() -> Result<(), PlatformError> {
    let path = detect_nordvpn_app().ok_or(PlatformError::NordVpnNotFound)?;
    #[cfg(windows)]
    {
        Command::new(path).spawn()?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(path).spawn()?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let _ = path;
        Err(PlatformError::Unsupported(
            "NordVPN for Linux is a command-line app; start it from your app menu or run 'nordvpn connect' in a terminal".to_string(),
        ))
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = path;
        Err(PlatformError::Unsupported(
            "launching NordVPN is not available on this platform".to_string(),
        ))
    }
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
    /// This process owns the single-instance mutex and listener.
    Primary(SingleInstance),
    /// An existing OxidBit process received our magnet arguments; exit now.
    Forwarded,
}

/// Owning handle for the Windows named mutex. Closing the handle (or exiting
/// the process) releases the mutex.
struct NamedMutex {
    #[cfg(windows)]
    handle: isize,
}

impl Drop for NamedMutex {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            CloseHandle(self.handle as HANDLE);
        }
    }
}

#[cfg(windows)]
fn acquire_named_mutex_named(name: &str) -> io::Result<Option<NamedMutex>> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // Windows does not clear the thread's last error on success. Reset it
    // before CreateMutexW so a stale ERROR_ALREADY_EXISTS cannot make a
    // freshly created mutex look like an existing one.
    // SAFETY: SetLastError has no preconditions and affects only this thread.
    unsafe {
        SetLastError(0);
    }
    // SAFETY: `wide` is a valid NUL-terminated UTF-16 string for this call.
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
    if handle.is_null() {
        // Keep the OS error (access denied or privilege not held) so the
        // caller can decide whether to forward or try the local fallback.
        return Err(io::Error::last_os_error());
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(ERROR_ALREADY_EXISTS as i32) {
        unsafe {
            CloseHandle(handle);
        }
        return Ok(None);
    }
    Ok(Some(NamedMutex {
        handle: handle as isize,
    }))
}

#[cfg(windows)]
static ACTIVATION_PENDING: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
fn activate_window_for_process(pid: u32) -> bool {
    struct Search {
        pid: u32,
        hwnd: HWND,
    }
    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: `lparam` is the valid `&mut Search` passed to EnumWindows
        // below, and the callback runs synchronously on this thread.
        let search = unsafe { &mut *(lparam as *mut Search) };
        let mut owner = 0u32;
        // SAFETY: `hwnd` is a window handle supplied by EnumWindows.
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut owner);
        }
        // Only unowned top-level windows: skip dialogs and other owned windows.
        if owner == search.pid
            && unsafe { IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() }
        {
            search.hwnd = hwnd;
            return 0;
        }
        1
    }
    let mut search = Search {
        pid,
        hwnd: std::ptr::null_mut(),
    };
    unsafe {
        EnumWindows(
            Some(callback),
            &mut search as *mut Search as LPARAM,
        );
        if search.hwnd.is_null() {
            return false;
        }
        // Only un-minimize a minimized window; do not un-maximize a maximized one.
        if IsIconic(search.hwnd) != 0 {
            ShowWindow(search.hwnd, SW_RESTORE);
        } else {
            ShowWindow(search.hwnd, SW_SHOW);
        }
        BringWindowToTop(search.hwnd);
        SetForegroundWindow(search.hwnd);
    }
    true
}

/// Bring the primary window forward when another launch reaches us. A launch
/// during startup can arrive before the window exists, so retry for a while.
#[cfg(windows)]
fn request_activation() {
    if ACTIVATION_PENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = thread::Builder::new()
        .name("oxidbit-activate".to_string())
        .spawn(|| {
            for _ in 0..150 {
                if activate_window_for_process(std::process::id()) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
            ACTIVATION_PENDING.store(false, Ordering::SeqCst);
        });
}

#[cfg(not(windows))]
fn request_activation() {}

#[cfg(windows)]
fn process_image_is_oxidbit(pid: u32) -> bool {
    // SAFETY: documented Win32 calls; the process handle is checked and closed.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut buffer = vec![0u16; 32_768];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            buffer.as_mut_ptr(),
            &mut len,
        );
        CloseHandle(handle);
        if ok == 0 || len == 0 {
            return false;
        }
        let path = String::from_utf16_lossy(&buffer[..len as usize]);
        Path::new(&path)
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("oxidbit.exe"))
    }
}

/// True when another `oxidbit.exe` process owns a top-level window. Older
/// builds hold the single-instance port without a mutex or handshake reply;
/// this check keeps a new launch from treating them as an unrelated listener.
#[cfg(windows)]
fn has_running_oxidbit_window() -> bool {
    struct Search {
        own_pid: u32,
        found: bool,
    }
    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: `lparam` is the valid `&mut Search` passed to EnumWindows
        // below, and the callback runs synchronously on this thread.
        let search = unsafe { &mut *(lparam as *mut Search) };
        if search.found {
            return 0;
        }
        let mut pid = 0u32;
        // SAFETY: `hwnd` is a window handle supplied by EnumWindows.
        let owned = unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            GetWindow(hwnd, GW_OWNER)
        };
        if pid == 0 || pid == search.own_pid || !owned.is_null() {
            return 1;
        }
        if process_image_is_oxidbit(pid) {
            search.found = true;
            return 0;
        }
        1
    }
    let mut search = Search {
        own_pid: std::process::id(),
        found: false,
    };
    // SAFETY: the callback and pointer stay valid for the synchronous call.
    unsafe {
        EnumWindows(
            Some(callback),
            &mut search as *mut Search as LPARAM,
        );
    }
    search.found
}

/// A running single-instance listener. Incoming magnet links are queued until
/// [`SingleInstance::poll_forwarded`] drains them.
pub struct SingleInstance {
    queue: Arc<Mutex<VecDeque<String>>>,
    stop: Arc<AtomicBool>,
    /// Set when a second launch asks this instance to show its window.
    activation: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    _mutex: Option<NamedMutex>,
}

impl SingleInstance {
    /// Take the machine-wide single-instance mutex, or forward arguments to the
    /// running instance and return [`InstanceRole::Forwarded`].
    ///
    /// Only `magnet:` arguments and existing `.torrent` files are forwarded.
    pub fn acquire_or_forward() -> io::Result<InstanceRole> {
        let addr: SocketAddr = SINGLE_INSTANCE_ADDR
            .parse()
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))?;
        let args: Vec<String> = env::args().skip(1).collect();
        Self::acquire_or_forward_at(addr, &args)
    }

    #[cfg(windows)]
    fn acquire_or_forward_at(addr: SocketAddr, args: &[String]) -> io::Result<InstanceRole> {
        Self::acquire_or_forward_with_fallback(
            addr,
            args,
            SINGLE_INSTANCE_MUTEX,
            SINGLE_INSTANCE_MUTEX_SESSION,
            acquire_named_mutex_named,
        )
    }

    #[cfg(not(windows))]
    fn acquire_or_forward_at(addr: SocketAddr, args: &[String]) -> io::Result<InstanceRole> {
        Self::acquire_or_forward_with_mutex(addr, args, SINGLE_INSTANCE_MUTEX)
    }

    #[cfg(windows)]
    fn acquire_or_forward_with_fallback<F>(
        addr: SocketAddr,
        args: &[String],
        global_name: &str,
        session_name: &str,
        acquire: F,
    ) -> io::Result<InstanceRole>
    where
        F: Fn(&str) -> io::Result<Option<NamedMutex>>,
    {
        match acquire(global_name) {
            Ok(Some(mutex)) => {
                Self::primary_or_forward_with_mutex(addr, args, mutex, has_running_oxidbit_window)
            }
            Ok(None) => Self::forward_existing(addr, args),
            Err(err) if is_mutex_permission_error(&err) => {
                // Windows normally lets a standard user create Global\ mutexes,
                // but locked-down systems can deny it. Forward to a primary if
                // one answers; otherwise use the session-local mutex so one
                // copy can still run in this session.
                if let Ok(role) = Self::forward_existing(addr, args) {
                    return Ok(role);
                }
                match acquire(session_name)? {
                    Some(mutex) => Self::primary_or_forward_with_mutex(
                        addr,
                        args,
                        mutex,
                        has_running_oxidbit_window,
                    ),
                    None => Self::forward_existing(addr, args),
                }
            }
            Err(err) => Err(err),
        }
    }

    #[cfg(windows)]
    fn forward_existing(addr: SocketAddr, args: &[String]) -> io::Result<InstanceRole> {
        match forward_with_retry(addr, args) {
            Ok(()) => Ok(InstanceRole::Forwarded),
            Err(err) => Err(io::Error::new(
                err.kind(),
                format!("OxidBit is already running, but the running copy did not accept this launch: {err}"),
            )),
        }
    }

    #[cfg(all(windows, test))]
    fn acquire_or_forward_with_mutex(
        addr: SocketAddr,
        args: &[String],
        mutex_name: &str,
    ) -> io::Result<InstanceRole> {
        Self::acquire_or_forward_with_mutex_and_legacy(addr, args, mutex_name, || false)
    }

    #[cfg(all(windows, test))]
    fn acquire_or_forward_with_mutex_and_legacy<F>(
        addr: SocketAddr,
        args: &[String],
        mutex_name: &str,
        legacy_running: F,
    ) -> io::Result<InstanceRole>
    where
        F: Fn() -> bool,
    {
        // The named mutex is the source of truth for exclusivity. It is race
        // safe: exactly one process gets a new mutex handle; all others get
        // ERROR_ALREADY_EXISTS and forward instead of starting another GUI.
        match acquire_named_mutex_named(mutex_name)? {
            Some(mutex) => {
                Self::primary_or_forward_with_mutex(addr, args, mutex, legacy_running)
            }
            None => Self::forward_existing(addr, args),
        }
    }

    #[cfg(windows)]
    fn primary_or_forward_with_mutex<F>(
        addr: SocketAddr,
        args: &[String],
        mutex: NamedMutex,
        legacy_running: F,
    ) -> io::Result<InstanceRole>
    where
        F: Fn() -> bool,
    {
        match TcpListener::bind(addr) {
            Ok(listener) => {
                listener.set_nonblocking(true)?;
                Ok(InstanceRole::Primary(Self::start_listener(
                    listener,
                    Some(mutex),
                )?))
            }
            Err(_bind_err) => {
                // New builds answer the hello line. Older builds ignore it and
                // still accept the forwarded lines, but send no welcome. If no
                // welcome arrives, only treat the port as an existing OxidBit
                // when another oxidbit.exe window is running; an unrelated
                // listener must not block startup.
                if forward_to(addr, args).is_ok() {
                    drop(mutex);
                    return Ok(InstanceRole::Forwarded);
                }
                if legacy_running() {
                    drop(mutex);
                    return Ok(InstanceRole::Forwarded);
                }
                Ok(InstanceRole::Primary(Self::without_listener(Some(mutex))))
            }
        }
    }

    #[cfg(not(windows))]
    fn acquire_or_forward_with_mutex(
        addr: SocketAddr,
        args: &[String],
        _mutex_name: &str,
    ) -> io::Result<InstanceRole> {
        match TcpListener::bind(addr) {
            Ok(listener) => {
                listener.set_nonblocking(true)?;
                Ok(InstanceRole::Primary(Self::start_listener(listener, None)?))
            }
            // The listener bind is the lock on non-Windows platforms. If the
            // bind failed, another instance may still be starting its listener,
            // so retry briefly before giving up.
            Err(bind_err) => match forward_with_retry(addr, args) {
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

    fn start_listener(listener: TcpListener, mutex: Option<NamedMutex>) -> io::Result<Self> {
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let activation = Arc::new(AtomicBool::new(false));
        let thread_queue = Arc::clone(&queue);
        let thread_stop = Arc::clone(&stop);
        let thread_activation = Arc::clone(&activation);
        let handle = thread::Builder::new()
            .name("oxidbit-single-instance".to_string())
            .spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _peer)) => {
                            // Any second launch, with or without inputs, raises the window.
                            thread_activation.store(true, Ordering::SeqCst);
                            request_activation();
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
            activation,
            thread: Some(handle),
            _mutex: mutex,
        })
    }

    #[cfg(windows)]
    fn without_listener(mutex: Option<NamedMutex>) -> Self {
        Self {
            queue: Arc::new(Mutex::new(VecDeque::new())),
            stop: Arc::new(AtomicBool::new(false)),
            activation: Arc::new(AtomicBool::new(false)),
            thread: None,
            _mutex: mutex,
        }
    }

    /// True when another OxidBit launch asked this instance to show its main
    /// window since the last call. Clears the request.
    pub fn take_activation_request(&self) -> bool {
        self.activation.swap(false, Ordering::SeqCst)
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
        // `_mutex` drops after the listener stops, releasing the guard.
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

fn process_forward_line(line: &str, queue: &Arc<Mutex<VecDeque<String>>>) {
    let owned = line.to_owned();
    let mut items = extract_magnet_links(std::slice::from_ref(&owned));
    if items.is_empty() {
        if let Some(path) = forwarded_torrent_path(line) {
            items.push(path);
        }
    }
    if items.is_empty() {
        return;
    }
    let Ok(mut queue) = queue.lock() else {
        return;
    };
    for item in items {
        if queue.len() < MAX_QUEUED_LINKS {
            queue.push_back(item);
        }
    }
}

fn handle_connection(stream: TcpStream, queue: &Arc<Mutex<VecDeque<String>>>) {
    // BSD/macOS accepted sockets inherit O_NONBLOCK from the non-blocking
    // listener, which makes the first read return WouldBlock and drop the
    // forwarded magnet. Switch the connection back to blocking mode first.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    // Bound the bytes a local client can make us read per connection.
    let mut reader = BufReader::new(stream.take(MAX_FORWARD_BYTES));
    let mut first = String::new();
    match reader.read_line(&mut first) {
        Ok(0) | Err(_) => return,
        Ok(_) => {}
    }
    if first.trim_end_matches(['\r', '\n']) == FORWARD_HELLO_LINE {
        let inner = reader.get_mut();
        if inner.get_mut().write_all(FORWARD_READY_LINE.as_bytes()).is_err()
            || inner.get_mut().write_all(b"\n").is_err()
            || inner.get_mut().flush().is_err()
        {
            return;
        }
    } else {
        process_forward_line(first.trim_end_matches(['\r', '\n']), queue);
    }
    for line in reader.lines() {
        let Ok(line) = line else {
            break;
        };
        process_forward_line(&line, queue);
    }
}

#[cfg(windows)]
fn is_mutex_permission_error(err: &io::Error) -> bool {
    matches!(
        err.raw_os_error(),
        Some(code)
            if code == ERROR_ACCESS_DENIED as i32 || code == ERROR_PRIVILEGE_NOT_HELD as i32
    )
}

/// Retry briefly when a second launch races the primary's listener startup.
fn forward_with_retry(addr: SocketAddr, args: &[String]) -> io::Result<()> {
    const ATTEMPTS: usize = 6;
    let mut last = None;
    for attempt in 0..ATTEMPTS {
        match forward_to(addr, args) {
            Ok(()) => return Ok(()),
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::ConnectionRefused | io::ErrorKind::TimedOut
                ) && attempt + 1 < ATTEMPTS =>
            {
                last = Some(err);
                thread::sleep(Duration::from_millis(100));
            }
            Err(err) => return Err(err),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::new(io::ErrorKind::Other, "forward failed")))
}

fn forward_to(addr: SocketAddr, args: &[String]) -> io::Result<()> {
    let items = forwarded_inputs(args);
    // A freshly launched second copy normally has foreground rights. Pass them
    // on so the running copy can raise its window.
    #[cfg(windows)]
    unsafe {
        AllowSetForegroundWindow(ASFW_ANY);
    }
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(800))?;
    stream.set_write_timeout(Some(Duration::from_millis(800)))?;
    stream.write_all(FORWARD_HELLO_LINE.as_bytes())?;
    stream.write_all(b"\n")?;
    for item in items {
        stream.write_all(item.as_bytes())?;
        stream.write_all(b"\n")?;
    }
    stream.flush()?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    // New builds reply with the welcome line. Older builds send nothing, so a
    // short timeout is expected when forwarding to a legacy instance.
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    let mut reader = BufReader::new(stream.take(64));
    let mut welcome = String::new();
    reader.read_line(&mut welcome)?;
    if welcome.trim_end_matches(['\r', '\n']) != FORWARD_READY_LINE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "listener did not identify as OxidBit",
        ));
    }
    Ok(())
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
        let data = data_dir();
        let downloads = default_download_dir();
        #[cfg(windows)]
        {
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
            assert_eq!(data.file_name().and_then(|n| n.to_str()), Some("OxidBit"));
            if env::var_os("LOCALAPPDATA").is_some() {
                assert_eq!(
                    data.parent()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str()),
                    Some("Local")
                );
            }
        }
        #[cfg(target_os = "macos")]
        {
            assert_eq!(config.file_name().and_then(|n| n.to_str()), Some("OxidBit"));
            assert_eq!(data.file_name().and_then(|n| n.to_str()), Some("OxidBit"));
            if env::var_os("HOME").is_some() {
                assert_eq!(
                    config
                        .parent()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str()),
                    Some("Application Support")
                );
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            assert_eq!(config.file_name().and_then(|n| n.to_str()), Some("oxidbit"));
            assert_eq!(data.file_name().and_then(|n| n.to_str()), Some("oxidbit"));
            if env::var_os("HOME").is_some() && env::var_os("XDG_CONFIG_HOME").is_none() {
                assert_eq!(
                    config
                        .parent()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str()),
                    Some(".config")
                );
            }
            if env::var_os("HOME").is_some() && env::var_os("XDG_DATA_HOME").is_none() {
                assert_eq!(
                    data.parent()
                        .and_then(|p| p.parent())
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str()),
                    Some(".local")
                );
            }
        }
        let _ = (&config, &data);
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
    fn unsupported_error_names_the_platform_limit() {
        let message = PlatformError::Unsupported("feature X".to_string()).to_string();
        assert!(message.contains("not supported on this platform"), "{message}");
        assert!(message.contains("feature X"), "{message}");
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

    #[cfg(windows)]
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
    fn new_listener_answers_handshake_and_queues_inputs() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral listener");
        listener.set_nonblocking(true).expect("set nonblocking");
        let addr = listener.local_addr().expect("local addr");
        let primary =
            SingleInstance::start_listener(listener, None).expect("start listener thread");

        let link = format!("magnet:?xt=urn:btih:{HASH_A}");
        let mut stream = TcpStream::connect(addr).expect("connect listener");
        stream
            .set_read_timeout(Some(Duration::from_millis(1500)))
            .expect("set read timeout");
        let payload = format!("{FORWARD_HELLO_LINE}\n{link}\n");
        stream.write_all(payload.as_bytes()).expect("write hello");
        stream.flush().expect("flush hello");
        let _ = stream.shutdown(std::net::Shutdown::Write);

        let mut reader = BufReader::new(stream);
        let mut welcome = String::new();
        reader.read_line(&mut welcome).expect("read welcome");
        assert_eq!(
            welcome.trim_end_matches(['\r', '\n']),
            FORWARD_READY_LINE,
            "new listener must answer the handshake"
        );

        let mut received = Vec::new();
        for _ in 0..80 {
            received.extend(primary.poll_forwarded());
            if !received.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(received, vec![link]);
    }

    #[test]
    fn forward_to_rejects_listener_without_handshake_welcome() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind dummy listener");
        let addr = listener.local_addr().expect("local addr");
        let server = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut buf = [0u8; 128];
                let _ = stream.read(&mut buf);
            }
        });
        let link = format!("magnet:?xt=urn:btih:{HASH_A}");
        let result = forward_to(addr, std::slice::from_ref(&link));
        assert!(
            result.is_err(),
            "a listener that sends no welcome must not count as OxidBit"
        );
        server.join().expect("join dummy server");
    }

    #[cfg(windows)]
    fn busy_unrelated_listener() -> (SocketAddr, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind dummy listener");
        let addr = listener.local_addr().expect("local addr");
        let handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut buf = [0u8; 128];
                let _ = stream.read(&mut buf);
            }
        });
        (addr, handle)
    }

    #[cfg(windows)]
    #[test]
    fn unrelated_listener_does_not_block_primary_startup() {
        let (addr, server) = busy_unrelated_listener();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mutex_name = format!("Local\\OxidBitUnrelatedTest-{}-{nanos}", std::process::id());

        // The user's old OxidBit build may be running during tests, so inject
        // the legacy predicate instead of probing real windows here.
        let role = SingleInstance::acquire_or_forward_with_mutex_and_legacy(
            addr,
            &[],
            &mutex_name,
            || false,
        )
        .expect("startup with busy unrelated listener");
        match role {
            InstanceRole::Primary(instance) => {
                assert!(instance.poll_forwarded().is_empty());
            }
            InstanceRole::Forwarded => {
                panic!("unrelated listener must not count as an existing OxidBit")
            }
        }
        server.join().expect("join dummy server");
    }

    #[cfg(windows)]
    #[test]
    fn legacy_oxidbit_predicate_forwards_without_welcome() {
        let (addr, server) = busy_unrelated_listener();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mutex_name = format!("Local\\OxidBitLegacyTest-{}-{nanos}", std::process::id());

        let role = SingleInstance::acquire_or_forward_with_mutex_and_legacy(
            addr,
            &[],
            &mutex_name,
            || true,
        )
        .expect("legacy startup");
        assert!(
            matches!(role, InstanceRole::Forwarded),
            "a legacy oxidbit.exe without welcome must still count as running"
        );
        let probe = acquire_named_mutex_named(&mutex_name).expect("probe mutex");
        assert!(
            probe.is_some(),
            "the legacy forwarded path must release the mutex"
        );
        drop(probe);
        server.join().expect("join dummy server");
    }

    #[test]
    fn single_instance_forwards_only_magnets() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral listener");
        listener.set_nonblocking(true).expect("set nonblocking");
        let addr = listener.local_addr().expect("local addr");
        let primary =
            SingleInstance::start_listener(listener, None).expect("start listener thread");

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

    #[cfg(windows)]
    #[test]
    fn named_mutex_is_exclusive_and_releases_on_drop() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let name = format!("Local\\OxidBitTest-{}-{nanos}", std::process::id());
        let first = acquire_named_mutex_named(&name).expect("first mutex acquire");
        assert!(first.is_some(), "first owner must get the mutex");
        let second = acquire_named_mutex_named(&name).expect("second mutex acquire");
        assert!(second.is_none(), "second owner must see the existing mutex");
        drop(second);
        drop(first);
        let again = acquire_named_mutex_named(&name).expect("mutex acquire after drop");
        assert!(again.is_some(), "mutex must be released when its handle drops");
    }

    #[cfg(windows)]
    #[test]
    fn stale_last_error_does_not_hide_new_mutex() {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::SeqCst);
        let name = format!("Local\\OxidBitStaleErrorTest-{}-{seq}", std::process::id());

        // Simulate earlier work on this thread leaving ERROR_ALREADY_EXISTS set.
        unsafe {
            SetLastError(ERROR_ALREADY_EXISTS);
        }
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(ERROR_ALREADY_EXISTS as i32)
        );

        let first = acquire_named_mutex_named(&name)
            .expect("fresh mutex acquire")
            .expect("stale last error must not mark a newly created mutex as existing");
        drop(first);
        let again = acquire_named_mutex_named(&name)
            .expect("mutex reacquire after drop")
            .expect("mutex must be released when its handle drops");
        drop(again);
    }

    #[cfg(windows)]
    #[test]
    fn global_mutex_permission_error_falls_back_to_session_mutex() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral listener");
        let addr = listener.local_addr().expect("local addr");
        drop(listener);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let global_name = format!("Global\\OxidBitDeniedTest-{}-{nanos}", std::process::id());
        let local_name = format!("Local\\OxidBitFallbackTest-{}-{nanos}", std::process::id());

        let acquire = |name: &str| -> io::Result<Option<NamedMutex>> {
            if name == global_name {
                Err(io::Error::from_raw_os_error(ERROR_PRIVILEGE_NOT_HELD as i32))
            } else {
                acquire_named_mutex_named(name)
            }
        };

        let primary = match SingleInstance::acquire_or_forward_with_fallback(
            addr,
            &[],
            &global_name,
            &local_name,
            acquire,
        )
        .expect("fallback primary acquire")
        {
            InstanceRole::Primary(instance) => instance,
            InstanceRole::Forwarded => panic!("global denial with no primary must fall back"),
        };
        // The session-local mutex must now be held by the primary.
        assert!(
            acquire_named_mutex_named(&local_name)
                .expect("probe local mutex")
                .is_none(),
            "fallback primary must hold the session-local mutex"
        );

        let link = format!("magnet:?xt=urn:btih:{HASH_A}");
        let second = SingleInstance::acquire_or_forward_with_fallback(
            addr,
            std::slice::from_ref(&link),
            &global_name,
            &local_name,
            acquire,
        )
        .expect("second launch");
        assert!(
            matches!(second, InstanceRole::Forwarded),
            "second launch must forward to the fallback primary"
        );
        let mut received = Vec::new();
        for _ in 0..80 {
            received.extend(primary.poll_forwarded());
            if !received.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(received, vec![link]);
    }

    #[cfg(windows)]
    #[test]
    fn second_launch_forwards_and_exits_while_primary_holds_mutex() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral listener");
        let addr = listener.local_addr().expect("local addr");
        drop(listener);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mutex_name = format!("Local\\OxidBitTest-{}-{nanos}", std::process::id());

        let primary =
            match SingleInstance::acquire_or_forward_with_mutex(addr, &[], &mutex_name)
                .expect("primary acquire")
            {
                InstanceRole::Primary(instance) => instance,
                InstanceRole::Forwarded => panic!("first launch must become primary"),
            };
        let link = format!("magnet:?xt=urn:btih:{HASH_A}");
        let second = SingleInstance::acquire_or_forward_with_mutex(
            addr,
            std::slice::from_ref(&link),
            &mutex_name,
        )
        .expect("second launch");
        assert!(
            matches!(second, InstanceRole::Forwarded),
            "second launch must forward and exit while the primary mutex is held"
        );
        let mut received = Vec::new();
        for _ in 0..80 {
            received.extend(primary.poll_forwarded());
            if !received.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(received, vec![link]);
    }

    #[test]
    fn single_instance_reports_activation_requests_once() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral listener");
        listener.set_nonblocking(true).expect("set nonblocking");
        let addr = listener.local_addr().expect("local addr");
        let primary =
            SingleInstance::start_listener(listener, None).expect("start listener thread");
        assert!(!primary.take_activation_request());

        forward_to(addr, &[]).expect("forward second launch");
        let mut activated = false;
        for _ in 0..80 {
            if primary.take_activation_request() {
                activated = true;
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert!(
            activated,
            "a second launch must ask the primary window to show"
        );
        assert!(
            !primary.take_activation_request(),
            "an activation request is consumed once"
        );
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
        let primary =
            SingleInstance::start_listener(listener, None).expect("start listener thread");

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
