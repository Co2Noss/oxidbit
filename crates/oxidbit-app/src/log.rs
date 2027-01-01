//! Local rotating application log with secret redaction.
//!
//! Logs stay on the user's machine under `<config_dir>/logs/oxidbit.log`.
//! Nothing here sends data over the network, and logging failures are ignored
//! so a full or read-only disk can never stop the app.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, OnceLock, TryLockError};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::settings::app_config_dir;

const LOG_FILE_NAME: &str = "oxidbit.log";
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
const OLD_FILES: usize = 3;
const MAX_MESSAGE_CHARS: usize = 8 * 1024;

static INIT: Once = Once::new();
static WRITE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

/// Install the panic hook and write a startup marker. Safe to call more than once.
pub(crate) fn init() {
    INIT.call_once(|| {
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let location = info
                .location()
                .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
                .unwrap_or_else(|| "unknown location".to_string());
            let message = if let Some(text) = info.payload().downcast_ref::<&str>() {
                (*text).to_string()
            } else if let Some(text) = info.payload().downcast_ref::<String>() {
                text.clone()
            } else {
                "non-string panic payload".to_string()
            };
            write("PANIC", "panic", &format!("{message} at {location}"));
            default_hook(info);
        }));
        write("INFO", "log", "logging started");
    });
}

/// Folder that holds the rotating application log files.
pub(crate) fn logs_dir() -> PathBuf {
    app_config_dir().join("logs")
}

/// Delete all application log files (`oxidbit.log` and its rotated copies).
/// Returns how many files were removed.
pub(crate) fn clear() -> Result<usize, String> {
    clear_in(&logs_dir())
}

fn clear_in(dir: &Path) -> Result<usize, String> {
    let path = dir.join(LOG_FILE_NAME);
    let mut removed = 0usize;
    for candidate in log_paths(&path) {
        match fs::remove_file(&candidate) {
            Ok(()) => removed += 1,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(format!("cannot remove {}: {err}", candidate.display()));
            }
        }
    }
    Ok(removed)
}

/// Append one redacted log line. Never panics.
pub(crate) fn write(level: &str, category: &str, message: &str) {
    if cfg!(test) {
        return;
    }
    let line = format_line(level, category, message);
    let path = app_config_dir().join("logs").join(LOG_FILE_NAME);
    let lock = WRITE_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = match lock.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        // Never deadlock if a panic happens while another thread is logging.
        Err(TryLockError::WouldBlock) => return,
    };
    append_line(&path, &line, MAX_LOG_BYTES);
}

#[allow(dead_code)]
pub(crate) fn info(category: &str, message: &str) {
    write("INFO", category, message);
}

#[allow(dead_code)]
pub(crate) fn warn(category: &str, message: &str) {
    write("WARN", category, message);
}

#[allow(dead_code)]
pub(crate) fn error(category: &str, message: &str) {
    write("ERROR", category, message);
}

fn format_line(level: &str, category: &str, message: &str) -> String {
    let clean_category: String = category
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        .take(32)
        .collect();
    let message: String = message.chars().take(MAX_MESSAGE_CHARS).collect();
    let redacted = redact_secrets(&message).replace(['\r', '\n'], " ");
    format!(
        "{} {:<5} {} {}\n",
        format_utc_now(),
        level,
        if clean_category.is_empty() {
            "app"
        } else {
            clean_category.as_str()
        },
        redacted
    )
}

fn log_paths(path: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::with_capacity(OLD_FILES + 1);
    paths.push(path.to_path_buf());
    for index in 1..=OLD_FILES {
        let mut name = path.as_os_str().to_os_string();
        name.push(format!(".{index}"));
        paths.push(PathBuf::from(name));
    }
    paths
}

fn append_line(path: &Path, line: &str, max_bytes: u64) {
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let _ = rotate_if_needed(path, line.len() as u64, max_bytes);
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let _ = file.write_all(line.as_bytes());
}

fn rotate_if_needed(path: &Path, incoming: u64, max_bytes: u64) -> std::io::Result<bool> {
    let existing = fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    if existing == 0 || existing.saturating_add(incoming) <= max_bytes {
        return Ok(false);
    }
    let paths = log_paths(path);
    let _ = fs::remove_file(&paths[OLD_FILES]);
    for index in (1..OLD_FILES).rev() {
        if paths[index].exists() {
            let _ = fs::rename(&paths[index], &paths[index + 1]);
        }
    }
    fs::rename(&paths[0], &paths[1])?;
    Ok(true)
}

fn format_utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

/// Redact secrets that can appear in error messages and diagnostics.
pub(crate) fn redact_secrets(input: &str) -> String {
    let mut out = redact_magnets(input);
    out = redact_known_assignments(&out);
    out = redact_query_params(&out);
    redact_bearer(&out)
}

fn redact_magnets(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    let mut search = 0usize;
    while let Some(rel) = lower[search..].find("magnet:?") {
        let start = search + rel;
        if start < cursor {
            search = start + 8;
            continue;
        }
        out.push_str(&input[cursor..start]);
        out.push_str("magnet:?[redacted]");
        let mut end = start + 8;
        while end < bytes.len() {
            let b = bytes[end];
            if b.is_ascii_whitespace() || matches!(b, b'"' | b'\'' | b'>' | b')' | b']' | b'}') {
                break;
            }
            end += 1;
        }
        cursor = end;
        search = end;
    }
    out.push_str(&input[cursor..]);
    out
}

fn redact_known_assignments(input: &str) -> String {
    const KEYWORDS: [&str; 8] = [
        "privatekey",
        "private_key",
        "presharedkey",
        "preshared_key",
        "password",
        "passwd",
        "secret",
        "token",
    ];
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    let mut search = 0usize;
    while search < lower.len() {
        let Some((start, keyword)) = KEYWORDS
            .iter()
            .filter_map(|keyword| {
                lower[search..]
                    .find(keyword)
                    .map(|rel| (search + rel, *keyword))
            })
            .min_by_key(|(start, _)| *start)
        else {
            break;
        };
        let keyword_end = start + keyword.len();
        // Match `key = value` or `"key": "value"` forms only.
        let mut pos = keyword_end;
        let trimmed_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos < bytes.len()
            && matches!(bytes[pos], b'"' | b'\'')
            && pos == trimmed_start
        {
            pos += 1;
            while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
        }
        if pos >= bytes.len() || !matches!(bytes[pos], b'=' | b':') {
            search = keyword_end.max(search + 1);
            continue;
        }
        pos += 1;
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos < bytes.len() && matches!(bytes[pos], b'"' | b'\'') {
            pos += 1;
        }
        let value_start = pos;
        let mut value_end = pos;
        while value_end < bytes.len() {
            let b = bytes[value_end];
            if b.is_ascii_whitespace()
                || matches!(b, b'"' | b'\'' | b',' | b';' | b')' | b']' | b'}' | b'&')
            {
                break;
            }
            value_end += 1;
        }
        if value_end <= value_start {
            search = keyword_end.max(search + 1);
            continue;
        }
        if start < cursor {
            search = value_end.max(search + 1);
            continue;
        }
        out.push_str(&input[cursor..value_start]);
        out.push_str("[redacted]");
        cursor = value_end;
        search = value_end.max(search + 1);
    }
    out.push_str(&input[cursor..]);
    out
}

fn redact_query_params(input: &str) -> String {
    let bytes = input.as_bytes();
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    let mut search = 0usize;
    while search < bytes.len() {
        let sep = match bytes[search..].iter().position(|b| *b == b'?' || *b == b'&') {
            Some(rel) => search + rel,
            None => break,
        };
        let name_start = sep + 1;
        let mut eq = name_start;
        while eq < bytes.len()
            && !bytes[eq].is_ascii_whitespace()
            && !matches!(bytes[eq], b'&' | b'=' | b'"' | b'\'' | b')' | b']' | b'}')
        {
            eq += 1;
        }
        if eq >= bytes.len() || bytes[eq] != b'=' {
            search = sep + 1;
            continue;
        }
        let name = &lower[name_start..eq];
        let sensitive = ["key", "token", "secret", "password", "passwd", "auth"]
            .iter()
            .any(|needle| name.contains(needle));
        if !sensitive {
            search = eq + 1;
            continue;
        }
        let mut value_end = eq + 1;
        while value_end < bytes.len()
            && !bytes[value_end].is_ascii_whitespace()
            && !matches!(
                bytes[value_end],
                b'&' | b'"' | b'\'' | b')' | b']' | b'}'
            )
        {
            value_end += 1;
        }
        if value_end > eq + 1 && eq + 1 >= cursor {
            out.push_str(&input[cursor..eq + 1]);
            out.push_str("[redacted]");
            cursor = value_end;
        }
        search = value_end.max(search + 1);
    }
    out.push_str(&input[cursor..]);
    out
}

fn redact_bearer(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    let mut search = 0usize;
    while let Some(rel) = lower[search..].find("bearer ") {
        let token_start = search + rel + 7;
        let mut token_end = token_start;
        while token_end < bytes.len()
            && !bytes[token_end].is_ascii_whitespace()
            && !matches!(bytes[token_end], b'"' | b'\'' | b')' | b']' | b'}' | b',')
        {
            token_end += 1;
        }
        if token_end > token_start && token_start >= cursor {
            out.push_str(&input[cursor..token_start]);
            out.push_str("[redacted]");
            cursor = token_end;
        }
        search = token_end.max(search + 1);
    }
    out.push_str(&input[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redaction_hides_keys_magnets_and_query_secrets() {
        let text = "PrivateKey = abc+/def==\nPresharedKey: xyz\n{\"private_key\":\"jsonsecret\",\"name\":\"ok\"}\nmagnet:?xt=urn:btih:abc&dn=name&tr=tracker\nurl=https://x.test/a?token=secret&ok=1&api_key=abc&z=2\nAuthorization: Bearer topsecret";
        let redacted = redact_secrets(text);
        assert!(!redacted.contains("abc+/def=="));
        assert!(!redacted.contains("PresharedKey: xyz"));
        assert!(!redacted.contains("urn:btih:abc"));
        assert!(redacted.contains("magnet:?[redacted]"));
        assert!(!redacted.contains("token=secret"));
        assert!(redacted.contains("token=[redacted]"));
        assert!(!redacted.contains("api_key=abc"));
        assert!(redacted.contains("ok=1"));
        assert!(!redacted.contains("topsecret"));
        assert!(redacted.contains("Bearer [redacted]"));
        assert!(redacted.contains("PrivateKey = [redacted]"));
        assert!(!redacted.contains("jsonsecret"));
        assert!(redacted.contains("\"name\":\"ok\""));
    }

    #[test]
    fn log_lines_have_utc_timestamp_and_no_newlines() {
        let line = format_line("ERROR", "gate", "bad\nthing PrivateKey=abc");
        assert!(line.ends_with('\n'));
        assert_eq!(line.matches('\n').count(), 1);
        assert!(line.contains(" ERROR gate bad thing PrivateKey=[redacted]"));
        let timestamp = line.split_whitespace().next().unwrap_or("");
        assert!(timestamp.starts_with("20"));
        assert!(timestamp.contains('T'));
        assert!(timestamp.ends_with('Z'));
    }

    #[test]
    fn rotation_keeps_bounded_old_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("oxidbit.log");
        for _ in 0..5 {
            append_line(&path, "0123456789012345678901234567890123456789\n", 64);
        }
        assert!(path.is_file());
        assert!(dir.path().join("oxidbit.log.1").is_file());
        assert!(dir.path().join("oxidbit.log.2").is_file());
        assert!(dir.path().join("oxidbit.log.3").is_file());
        assert!(!dir.path().join("oxidbit.log.4").exists());
        for path in log_paths(&dir.path().join("oxidbit.log")) {
            assert!(fs::metadata(&path).map(|m| m.len()).unwrap_or(0) <= 64);
        }
    }

    #[test]
    fn clear_removes_current_and_rotated_logs_and_ignores_missing() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join(LOG_FILE_NAME);
        fs::write(&log, b"line\n").unwrap();
        fs::write(dir.path().join("oxidbit.log.1"), b"old\n").unwrap();
        fs::write(dir.path().join("unrelated.txt"), b"keep").unwrap();
        assert_eq!(clear_in(dir.path()).unwrap(), 2);
        assert!(!log.exists());
        assert!(!dir.path().join("oxidbit.log.1").exists());
        assert!(dir.path().join("unrelated.txt").exists());
        assert_eq!(clear_in(dir.path()).unwrap(), 0);
    }

    #[test]
    fn civil_dates_cover_epoch_and_leap_day() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }
}
