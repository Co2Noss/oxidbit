//! Persisted main-window placement (position, size, maximized state).
//!
//! Stored in `window.json` in the app config folder. Loading tolerates a
//! missing or corrupt file and sanitizes implausible values so a bad file can
//! never place the window off-screen or below its minimum size.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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

/// Tracks the live window placement and saves it to `window.json` at most
/// every 800 ms while the window is visible and not minimized.
pub(crate) struct WindowPlacementTracker {
    path: PathBuf,
    last_saved: Option<WindowPlacement>,
    pending: Option<WindowPlacement>,
    last_save: Option<Instant>,
}

impl WindowPlacementTracker {
    pub(crate) fn new(path: PathBuf) -> Self {
        let saved = load(&path);
        Self {
            path,
            last_saved: saved,
            pending: saved,
            last_save: None,
        }
    }

    /// The placement loaded from disk when the tracker was created.
    pub(crate) fn saved(&self) -> Option<WindowPlacement> {
        self.last_saved
    }

    /// Read the current viewport placement and save it when it changed. Skipped
    /// while hidden in the tray or minimized so the saved placement stays the
    /// normal window.
    pub(crate) fn observe(&mut self, ctx: &egui::Context, hidden: bool) {
        if hidden {
            return;
        }
        let viewport = ctx.input(|i| i.viewport().clone());
        if viewport.minimized.unwrap_or(false) {
            return;
        }
        let Some(size_rect) = viewport.inner_rect.or(viewport.outer_rect) else {
            return;
        };
        let pos_rect = viewport.outer_rect.unwrap_or(size_rect);
        let maximized = viewport.maximized.unwrap_or(false);
        let placement = if maximized {
            match self.pending.or(self.last_saved) {
                Some(mut normal) => {
                    normal.maximized = true;
                    normal
                }
                None => WindowPlacement {
                    x: pos_rect.min.x,
                    y: pos_rect.min.y,
                    width: size_rect.width(),
                    height: size_rect.height(),
                    maximized: true,
                },
            }
        } else {
            WindowPlacement {
                x: pos_rect.min.x,
                y: pos_rect.min.y,
                width: size_rect.width(),
                height: size_rect.height(),
                maximized: false,
            }
        };
        let Some(placement) = placement.sanitized() else {
            return;
        };
        self.pending = Some(placement);
        if self.pending != self.last_saved {
            let due = self
                .last_save
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(800));
            if due {
                self.flush();
            } else {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }
    }

    /// Write the last observed placement if it differs from the saved one.
    pub(crate) fn flush(&mut self) {
        let Some(placement) = self.pending else {
            return;
        };
        if self.last_saved == Some(placement) {
            return;
        }
        self.last_save = Some(Instant::now());
        if save(&self.path, &placement) {
            self.last_saved = Some(placement);
        }
    }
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
    fn tracker_saves_visible_placement_and_keeps_normal_size_when_maximized() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("window.json");
        let mut tracker = WindowPlacementTracker::new(path.clone());
        assert_eq!(tracker.saved(), None);
        let ctx = egui::Context::default();

        let mut info = egui::ViewportInfo::default();
        let normal = egui::Rect::from_min_size(egui::pos2(30.0, 40.0), egui::vec2(1400.0, 880.0));
        info.inner_rect = Some(normal);
        info.outer_rect = Some(normal);
        info.minimized = Some(false);
        info.maximized = Some(false);
        let mut raw = egui::RawInput::default();
        raw.viewports.insert(egui::ViewportId::ROOT, info);
        ctx.begin_pass(raw);
        tracker.observe(&ctx, false);
        let mut output = ctx.end_pass();
        output.textures_delta.clear();
        let expected = WindowPlacement {
            x: 30.0,
            y: 40.0,
            width: 1400.0,
            height: 880.0,
            maximized: false,
        };
        assert_eq!(tracker.saved(), Some(expected));
        assert_eq!(load(&path), Some(expected));

        // Maximizing keeps the last normal placement and only sets the flag.
        let mut info = egui::ViewportInfo::default();
        let full = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1920.0, 1040.0));
        info.inner_rect = Some(full);
        info.outer_rect = Some(full);
        info.minimized = Some(false);
        info.maximized = Some(true);
        let mut raw = egui::RawInput::default();
        raw.viewports.insert(egui::ViewportId::ROOT, info);
        ctx.begin_pass(raw);
        // Bypass the 800 ms write throttle for this test step.
        tracker.last_save = Some(Instant::now() - Duration::from_secs(1));
        tracker.observe(&ctx, false);
        let mut output = ctx.end_pass();
        output.textures_delta.clear();
        let maximized = WindowPlacement {
            maximized: true,
            ..expected
        };
        assert_eq!(tracker.saved(), Some(maximized));
        assert_eq!(load(&path), Some(maximized));

        // Hidden frames do not overwrite the saved placement.
        tracker.pending = Some(WindowPlacement {
            x: 100.0,
            ..expected
        });
        tracker.observe(&ctx, true);
        assert_eq!(tracker.saved(), Some(maximized));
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
