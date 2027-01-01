//! Completion actions: move finished torrent data and extract archives.
//!
//! These functions only touch the filesystem. The backend pauses a finished
//! torrent before a move and removes it from the engine afterwards, so the
//! engine never keeps seeding files that were moved away.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::archive;

/// Outcome of the completion actions for one torrent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompletionReport {
    /// Destination folder when every entry was moved there.
    pub moved_to: Option<PathBuf>,
    /// Top-level entries moved to the destination folder.
    pub moved_entries: Vec<String>,
    /// Archive files or folders created by extraction.
    pub extracted: Vec<PathBuf>,
    /// Human-readable errors for anything that did not complete.
    pub errors: Vec<String>,
}

impl CompletionReport {
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(dest) = &self.moved_to {
            parts.push(format!(
                "Moved {} item(s) to {}",
                self.moved_entries.len(),
                dest.display()
            ));
        }
        if !self.extracted.is_empty() {
            parts.push(format!("extracted {} archive(s)", self.extracted.len()));
        }
        if !self.errors.is_empty() {
            parts.push(format!("{} error(s)", self.errors.len()));
        }
        parts.join(", ")
    }
}

/// Top-level file or folder names owned by a torrent, relative to its output
/// folder. File names can use `/` or `\` separators.
pub fn top_level_entries(file_names: &[String], torrent_name: &str) -> Vec<String> {
    let mut entries = BTreeSet::new();
    for name in file_names {
        let normalized = name.replace('\\', "/");
        let clean = normalized.trim_start_matches("./");
        let first = clean.split('/').next().unwrap_or("").trim();
        if first.is_empty()
            || first == "."
            || first == ".."
            || first.contains(':')
            || first.contains('\0')
        {
            continue;
        }
        entries.insert(first.to_string());
    }
    if entries.is_empty() {
        let fallback = torrent_name
            .trim()
            .replace(['/', '\\', ':'], "_")
            .replace('\0', "");
        if !fallback.is_empty() && fallback != "." && fallback != ".." {
            entries.insert(fallback);
        }
    }
    entries.into_iter().collect()
}

/// Move finished files and/or extract archives for one torrent.
///
/// `file_names` are the torrent's file paths relative to `save_path`.
/// `move_to` is the target folder, or `None` to leave data in place.
/// Archives are extracted next to the data (in the move folder when moved).
pub fn run_completion(
    save_path: &Path,
    file_names: &[String],
    torrent_name: &str,
    move_to: Option<&Path>,
    extract: bool,
) -> CompletionReport {
    let mut report = CompletionReport::default();
    if move_to.is_none() && !extract {
        return report;
    }
    let entries = top_level_entries(file_names, torrent_name);
    if entries.is_empty() {
        report
            .errors
            .push("No downloaded files were found to process.".to_string());
        return report;
    }
    let source_root = if save_path.as_os_str().is_empty() {
        match fs::canonicalize(".") {
            Ok(path) => path,
            Err(err) => {
                report.errors.push(format!("Cannot resolve download folder: {err}"));
                return report;
            }
        }
    } else {
        save_path.to_path_buf()
    };
    if !source_root.is_dir() {
        report.errors.push(format!(
            "Download folder {} does not exist.",
            source_root.display()
        ));
        return report;
    }

    let mut extract_root = source_root.clone();
    let mut extract_entries = entries.clone();
    if let Some(dest) = move_to {
        if dest.as_os_str().is_empty() {
            report
                .errors
                .push("Choose a folder for completed downloads.".to_string());
            return report;
        }
        if let Err(err) = fs::create_dir_all(dest) {
            report
                .errors
                .push(format!("Cannot create {}: {err}", dest.display()));
            return report;
        }
        let source_canon = fs::canonicalize(&source_root).unwrap_or_else(|_| source_root.clone());
        let dest_canon = fs::canonicalize(dest).unwrap_or_else(|_| dest.to_path_buf());
        if dest_canon == source_canon || dest_canon.starts_with(&source_canon) {
            report.errors.push(
                "The move folder must be outside the torrent download folder.".to_string(),
            );
            return report;
        }
        let mut moved = Vec::new();
        for entry in &entries {
            let src = source_root.join(entry);
            if !src.exists() {
                continue;
            }
            let dst = dest.join(entry);
            if dst.exists() {
                report
                    .errors
                    .push(format!("'{entry}' already exists in the move folder."));
                continue;
            }
            match move_path(&src, &dst) {
                Ok(()) => moved.push(entry.clone()),
                Err(err) => report.errors.push(format!("Cannot move '{entry}': {err}")),
            }
        }
        if !report.errors.is_empty() {
            // A partial move would leave the torrent split across two folders.
            // Put already moved entries back when possible and skip extraction.
            let mut rollback_failed = false;
            for entry in &moved {
                if move_path(&dest.join(entry), &source_root.join(entry)).is_err() {
                    rollback_failed = true;
                }
            }
            if rollback_failed {
                report
                    .errors
                    .push("Some moved entries could not be restored to the download folder.".to_string());
                report.moved_entries = moved;
            }
            return report;
        }
        if moved.is_empty() {
            report
                .errors
                .push("No downloaded files were found to move.".to_string());
            return report;
        }
        report.moved_to = Some(dest.to_path_buf());
        report.moved_entries = moved.clone();
        extract_root = dest.to_path_buf();
        extract_entries = moved;
    }

    if extract {
        let archives = collect_archives(&extract_root, &extract_entries);
        for archive_path in archives {
            let parent = archive_path.parent().unwrap_or(extract_root.as_path());
            match archive::extract_archive(&archive_path, parent) {
                Ok(out) => report.extracted.push(out),
                Err(err) => {
                    let name = archive_path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| archive_path.display().to_string());
                    report.errors.push(format!("Cannot extract '{name}': {err}"));
                }
            }
        }
    }
    report
}

fn collect_archives(root: &Path, entries: &[String]) -> Vec<PathBuf> {
    let mut found = BTreeSet::new();
    for entry in entries {
        let path = root.join(entry);
        if path.is_file() {
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(archive::is_archive_name)
            {
                found.insert(path);
            }
        } else if path.is_dir() {
            collect_archives_in_dir(&path, 0, &mut found);
        }
    }
    found.into_iter().collect()
}

fn collect_archives_in_dir(dir: &Path, depth: usize, out: &mut BTreeSet<PathBuf>) {
    if depth > 3 {
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            collect_archives_in_dir(&path, depth + 1, out);
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(archive::is_archive_name)
        {
            out.insert(path);
        }
    }
}

/// Move one file or folder without overwriting anything in `dst`.
/// Folders are recreated with `create_dir`, which fails if the destination
/// exists. Files use an atomic hard link on Unix and `create_new` on copy.
fn move_path(src: &Path, dst: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.is_dir() {
        fs::create_dir(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            move_path(&entry.path(), &dst.join(entry.file_name()))?;
        }
        fs::remove_dir(src)
    } else if meta.is_file() {
        #[cfg(unix)]
        {
            match fs::hard_link(src, dst) {
                Ok(()) => return fs::remove_file(src),
                Err(err) if is_cross_device(&err) => {
                    copy_file_new(src, dst)?;
                    return fs::remove_file(src);
                }
                Err(_) => {}
            }
        }
        match fs::rename(src, dst) {
            Ok(()) => Ok(()),
            Err(err) if is_cross_device(&err) => {
                copy_file_new(src, dst)?;
                fs::remove_file(src)
            }
            Err(err) => Err(err),
        }
    } else {
        fs::rename(src, dst)
    }
}

fn is_cross_device(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::CrossesDevices {
        return true;
    }
    // Windows ERROR_NOT_SAME_DEVICE = 17, Unix EXDEV = 18.
    matches!(err.raw_os_error(), Some(17) | Some(18))
}

fn copy_file_new(src: &Path, dst: &Path) -> io::Result<()> {
    let mut input = fs::File::open(src)?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)?;
    io::copy(&mut input, &mut output)?;
    output.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::DeflateEncoder;
    use std::io::Write;

    fn tiny_zip(name: &str, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(data).unwrap();
        let payload = encoder.finish().unwrap();
        let crc = {
            let mut crc = flate2::Crc::new();
            crc.update(data);
            crc.sum()
        };
        let offset = 0u32;
        out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&payload);
        central.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&8u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&[0u8; 12]);
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        out.extend_from_slice(&[0u8; 4]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn top_level_entries_strip_nested_paths_and_bad_names() {
        let files = vec![
            "Show/video.mkv".to_string(),
            "Show/subs/en.srt".to_string(),
            "..\\evil.txt".to_string(),
            "extra.txt".to_string(),
        ];
        assert_eq!(
            top_level_entries(&files, "Ignored"),
            vec!["Show".to_string(), "extra.txt".to_string()]
        );
        assert_eq!(
            top_level_entries(&[], "Folder/Name"),
            vec!["Folder_Name".to_string()]
        );
    }

    #[test]
    fn move_then_extract_moves_files_and_unpacks_archive() {
        let dir = tempfile::tempdir().unwrap();
        let save = dir.path().join("downloads");
        let dest = dir.path().join("completed");
        fs::create_dir_all(save.join("Show")).unwrap();
        fs::write(save.join("Show").join("video.mkv"), b"video").unwrap();
        fs::write(save.join("Show").join("pack.zip"), tiny_zip("inside.txt", b"inside")).unwrap();
        let files = vec![
            "Show/video.mkv".to_string(),
            "Show/pack.zip".to_string(),
        ];
        let report = run_completion(&save, &files, "Show", Some(&dest), true);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.moved_to, Some(dest.clone()));
        assert_eq!(report.moved_entries, vec!["Show".to_string()]);
        assert!(!save.join("Show").exists());
        assert_eq!(fs::read(dest.join("Show").join("video.mkv")).unwrap(), b"video");
        let extracted = dest.join("Show").join("pack");
        assert!(report.extracted.contains(&extracted));
        assert_eq!(fs::read(extracted.join("inside.txt")).unwrap(), b"inside");
    }

    #[test]
    fn extract_only_leaves_data_in_place_and_reports_bad_destination() {
        let dir = tempfile::tempdir().unwrap();
        let save = dir.path().join("downloads");
        fs::create_dir_all(&save).unwrap();
        fs::write(save.join("pack.zip"), tiny_zip("a.txt", b"a")).unwrap();
        let files = vec!["pack.zip".to_string()];
        let report = run_completion(&save, &files, "pack", None, true);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.moved_to.is_none());
        assert!(save.join("pack").join("a.txt").is_file());

        let nested = save.join("sub");
        let report = run_completion(&save, &files, "pack", Some(&nested), false);
        assert!(!report.errors.is_empty());
        assert!(report.moved_to.is_none());
    }

    #[test]
    fn move_refuses_to_overwrite_existing_entry() {
        let dir = tempfile::tempdir().unwrap();
        let save = dir.path().join("downloads");
        let dest = dir.path().join("completed");
        fs::create_dir_all(save.join("Show")).unwrap();
        fs::create_dir_all(dest.join("Show")).unwrap();
        fs::write(save.join("Show").join("video.mkv"), b"v").unwrap();
        fs::write(dest.join("Show").join("video.mkv"), b"old").unwrap();
        let report = run_completion(
            &save,
            &["Show/video.mkv".to_string()],
            "Show",
            Some(&dest),
            false,
        );
        assert!(!report.errors.is_empty());
        assert!(report.moved_to.is_none());
        assert_eq!(fs::read(save.join("Show").join("video.mkv")).unwrap(), b"v");
        assert_eq!(fs::read(dest.join("Show").join("video.mkv")).unwrap(), b"old");
    }
}
