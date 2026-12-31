//! Per-user startup registration ("Start with Windows").
//!
//! The Windows implementation writes one value under
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, so it needs no
//! administrator rights and changes nothing outside the current user's hive.
//! Other platforms return [`PlatformError::Unsupported`].

#[cfg(any(windows, test))]
use std::path::Path;

use crate::PlatformError;

/// Value name under the Windows `Run` key.
#[cfg(any(windows, test))]
const STARTUP_VALUE: &str = "OxidBit";


/// Windows per-user Run key.
#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Command line stored in the startup entry: the quoted executable path.
///
/// The app reads its saved `start_minimized` setting on launch, so the entry
/// does not add extra flags.
#[cfg(any(windows, test))]
fn startup_command(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Enable or disable "Start with Windows" for the current user.
///
/// On Windows this sets or removes the `OxidBit` value under
/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, pointing at the
/// currently running executable. Disabling removes the value only; other
/// startup entries are not touched.
#[cfg(windows)]
pub fn set_start_with_windows(enabled: bool) -> Result<(), PlatformError> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if enabled {
        let exe = std::env::current_exe()?;
        if !exe.is_file() {
            return Err(PlatformError::InvalidPath(format!(
                "executable not found: {}",
                exe.display()
            )));
        }
        let (key, _) = hkcu
            .create_subkey(RUN_KEY)
            .map_err(|err| PlatformError::Registry(format!("open Run key: {err}")))?;
        key.set_value(STARTUP_VALUE, &startup_command(&exe))
            .map_err(|err| PlatformError::Registry(format!("write Run value: {err}")))?;
        return Ok(());
    }
    let key = match hkcu.open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE) {
        Ok(key) => key,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(PlatformError::Registry(format!("open Run key: {err}")));
        }
    };
    match key.delete_value(STARTUP_VALUE) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(PlatformError::Registry(format!("remove Run value: {err}"))),
    }
}

/// Enable or disable "Start with Windows" for the current user.
///
/// Only Windows supports this setting; other platforms return
/// [`PlatformError::Unsupported`].
#[cfg(not(windows))]
pub fn set_start_with_windows(_enabled: bool) -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported(
        "Start with Windows is only available on Windows".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_command_quotes_the_executable_path() {
        assert_eq!(
            startup_command(Path::new(r"C:\Program Files\OxidBit\oxidbit.exe")),
            "\"C:\\Program Files\\OxidBit\\oxidbit.exe\""
        );
        assert_eq!(startup_command(Path::new("/opt/oxidbit/oxidbit")), "\"/opt/oxidbit/oxidbit\"");
    }

    #[test]
    fn startup_value_name_is_stable() {
        assert_eq!(STARTUP_VALUE, "OxidBit");
    }

    #[cfg(not(windows))]
    #[test]
    fn start_with_windows_is_unsupported_off_windows() {
        assert!(matches!(
            set_start_with_windows(false),
            Err(PlatformError::Unsupported(_))
        ));
    }
}
