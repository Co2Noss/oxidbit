//! Persisted main-window placement (position, size, maximized state).
//!
//! Stored in `window.json` in the app config folder. Loading tolerates a
//! missing or corrupt file and sanitizes implausible values so a bad file can
//! never place the window off-screen or below its minimum size.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Minimum window content size, matching the viewport's min inner size.
pub(crate) const MIN_WIDTH: f32 = 1180.0;
pub(crate) const MIN_HEIGHT: f32 = 720.0;
/// Upper bound for restored window dimensions.
const MAX_SIZE: f32 = 10_000.0;
/// Reject positions this far from the origin as corrupt.
const MAX_POSITION: f32 = 32_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct WindowPlacement {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
}

impl WindowPlacement {
    /// Return a usable placement, or `None` when the position or size is
    /// unusable. Sizes are clamped to the window limits.
    pub(crate) fn sanitized(self) -> Option<Self> {
        if !self.x.is_finite()
            || !self.y.is_finite()
            || !self.width.is_finite()
            || !self.height.is_finite()
        {
            return None;
        }
        if self.x.abs() > MAX_POSITION || self.y.abs() > MAX_POSITION {
            return None;
        }
        Some(Self {
            x: self.x,
            y: self.y,
            width: self.width.clamp(MIN_WIDTH, MAX_SIZE),
            height: self.height.clamp(MIN_HEIGHT, MAX_SIZE),
            maximized: self.maximized,
        })
    }
}

/// Load the saved placement. Returns `None` when the file is missing, corrupt,
/// or contains an unusable position.
pub(crate) fn load(path: &Path) -> Option<WindowPlacement> {
    let raw = fs::read_to_string(path).ok()?;
    let parsed: WindowPlacement = serde_json::from_str(&raw).ok()?;
    parsed.sanitized()
}

/// Save the placement atomically (temp file, sync, rename). Returns `false`
/// when the placement is unusable or the write fails.
pub(crate) fn save(path: &Path, placement: &WindowPlacement) -> bool {
    let Some(placement) = placement.sanitized() else {
        return false;
    };
    let Ok(json) = serde_json::to_vec_pretty(&placement) else {
        return false;
    };
    write_atomic(path, &json).is_ok()
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let result = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> WindowPlacement {
        WindowPlacement {
            x: 120.0,
            y: 80.0,
            width: 1440.0,
            height: 900.0,
            maximized: false,
        }
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("window.json");
        let placement = WindowPlacement {
            maximized: true,
            ..sample()
        };
        assert!(save(&path, &placement));
        assert_eq!(load(&path), Some(placement));
    }

    #[test]
    fn load_missing_or_corrupt_file_returns_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("window.json");
        assert_eq!(load(&path), None);
        fs::write(&path, b"{ not json").unwrap();
        assert_eq!(load(&path), None);
        // Out-of-range positions in the file are rejected too.
        fs::write(
            &path,
            br#"{"x": 99999.0, "y": 20.0, "width": 1500.0, "height": 900.0, "maximized": false}"#,
        )
        .unwrap();
        assert_eq!(load(&path), None);
        // A valid file without the maximized field defaults to not maximized.
        fs::write(
            &path,
            br#"{"x": 10.0, "y": 20.0, "width": 1500.0, "height": 900.0}"#,
        )
        .unwrap();
        assert_eq!(
            load(&path),
            Some(WindowPlacement {
                x: 10.0,
                y: 20.0,
                width: 1500.0,
                height: 900.0,
                maximized: false,
            })
        );
    }

    #[test]
    fn sanitize_rejects_non_finite_and_implausible_positions() {
        assert!(
            WindowPlacement {
                x: f32::NAN,
                ..sample()
            }
            .sanitized()
            .is_none()
        );
        assert!(
            WindowPlacement {
                y: f32::INFINITY,
                ..sample()
            }
            .sanitized()
            .is_none()
        );
        assert!(
            WindowPlacement {
                width: f32::NAN,
                ..sample()
            }
            .sanitized()
            .is_none()
        );
        assert!(
            WindowPlacement {
                height: f32::NEG_INFINITY,
                ..sample()
            }
            .sanitized()
            .is_none()
        );
        assert!(
            WindowPlacement {
                x: 100_000.0,
                ..sample()
            }
            .sanitized()
            .is_none()
        );
        assert!(
            WindowPlacement {
                y: -40_000.0,
                ..sample()
            }
            .sanitized()
            .is_none()
        );
    }

    #[test]
    fn sanitize_clamps_size_to_window_limits() {
        let tiny = WindowPlacement {
            width: 200.0,
            height: 100.0,
            ..sample()
        }
        .sanitized()
        .unwrap();
        assert_eq!((tiny.width, tiny.height), (MIN_WIDTH, MIN_HEIGHT));
        let huge = WindowPlacement {
            width: 50_000.0,
            height: 20_000.0,
            ..sample()
        }
        .sanitized()
        .unwrap();
        assert_eq!((huge.width, huge.height), (MAX_SIZE, MAX_SIZE));
        assert_eq!(sample().sanitized(), Some(sample()));
    }

    #[test]
    fn save_skips_unusable_placements() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("window.json");
        assert!(!save(
            &path,
            &WindowPlacement {
                x: f32::NAN,
                ..sample()
            }
        ));
        assert!(!path.exists());
    }
}
