//! Safe local archive extraction for completed downloads.
//!
//! Supports `.zip` (stored and deflate), `.tar`, `.tar.gz`/`.tgz` and single
//! `.gz` files without external archive crates. Every entry path is checked so
//! archives can never write outside the chosen destination folder. Entry count
//! and extracted byte totals are capped so a hostile archive cannot fill the
//! disk without limit.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use flate2::Crc;
use flate2::read::{DeflateDecoder, GzDecoder};

const MAX_ZIP_ENTRIES: usize = 10_000;
const MAX_ZIP_DIRECTORY_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const MAX_TAR_DEPTH: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
    Tar,
    TarGz,
    Gzip,
}

/// True when `name` ends with a supported archive extension.
pub fn is_archive_name(name: &str) -> bool {
    archive_kind(name).is_some()
}

/// Detect the archive type from a file name.
pub fn archive_kind(name: &str) -> Option<ArchiveKind> {
    let clean = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase();
    if clean.ends_with(".zip") {
        Some(ArchiveKind::Zip)
    } else if clean.ends_with(".tar.gz") || clean.ends_with(".tgz") {
        Some(ArchiveKind::TarGz)
    } else if clean.ends_with(".tar") {
        Some(ArchiveKind::Tar)
    } else if clean.ends_with(".gz") {
        Some(ArchiveKind::Gzip)
    } else {
        None
    }
}

/// File or folder name without the archive extension.
fn output_stem(file_name: &str) -> String {
    let lower = file_name.to_ascii_lowercase();
    let suffix = if lower.ends_with(".tar.gz") {
        7
    } else if lower.ends_with(".tgz") {
        4
    } else if lower.ends_with(".zip") || lower.ends_with(".tar") {
        4
    } else if lower.ends_with(".gz") {
        3
    } else {
        0
    };
    let end = file_name.len().saturating_sub(suffix);
    file_name[..end].trim_end_matches('.').to_string()
}

/// Extract one archive next to itself under `dest_root`.
///
/// `.zip`, `.tar` and `.tar.gz`/`.tgz` archives unpack into a new folder named
/// after the archive. A single `.gz` file decompresses to a file named after
/// the archive. Returns the created file or folder path.
pub fn extract_archive(archive: &Path, dest_root: &Path) -> Result<PathBuf, String> {
    let file_name = archive
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "archive has no file name".to_string())?;
    let kind = archive_kind(file_name)
        .ok_or_else(|| "unsupported archive type (use .zip, .tar, .tar.gz, .tgz or .gz)".to_string())?;
    let stem = output_stem(file_name);
    if stem.is_empty() {
        return Err("archive name has no stem".to_string());
    }
    fs::create_dir_all(dest_root)
        .map_err(|e| format!("cannot create {}: {e}", dest_root.display()))?;
    let dest = dest_root.join(&stem);
    if kind == ArchiveKind::Gzip {
        if dest.exists() {
            return Err(format!("{} already exists", dest.display()));
        }
        let input = File::open(archive)
            .map_err(|e| format!("cannot open {}: {e}", archive.display()))?;
        let mut decoder = GzDecoder::new(input);
        let mut output =
            File::create(&dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
        let mut budget = ByteBudget::new(MAX_ENTRY_BYTES);
        copy_limited(&mut decoder, &mut output, &mut budget, MAX_ENTRY_BYTES)?;
        output
            .flush()
            .map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
        return Ok(dest);
    }
    if dest.exists() {
        return Err(format!("{} already exists", dest.display()));
    }
    fs::create_dir_all(&dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
    let result = match kind {
        ArchiveKind::Zip => extract_zip(archive, &dest),
        ArchiveKind::Tar => {
            let input = File::open(archive)
                .map_err(|e| format!("cannot open {}: {e}", archive.display()))?;
            let mut reader = io::BufReader::new(input);
            extract_tar(&mut reader, &dest, 0)
        }
        ArchiveKind::TarGz => {
            let input = File::open(archive)
                .map_err(|e| format!("cannot open {}: {e}", archive.display()))?;
            let mut reader = GzDecoder::new(input);
            extract_tar(&mut reader, &dest, 0)
        }
        ArchiveKind::Gzip => unreachable!(),
    };
    if let Err(err) = result {
        let _ = fs::remove_dir_all(&dest);
        return Err(err);
    }
    Ok(dest)
}

struct ByteBudget {
    total: u64,
    limit: u64,
}

impl ByteBudget {
    fn new(limit: u64) -> Self {
        Self { total: 0, limit }
    }

    fn add(&mut self, bytes: u64) -> Result<(), String> {
        self.total = self.total.saturating_add(bytes);
        if self.total > self.limit {
            return Err("archive is too large to extract safely".to_string());
        }
        Ok(())
    }
}

fn copy_limited<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    budget: &mut ByteBudget,
    max_bytes: u64,
) -> Result<u64, String> {
    let mut buf = [0u8; 64 * 1024];
    let mut written = 0u64;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("cannot read archive data: {e}"))?;
        if n == 0 {
            break;
        }
        written = written.saturating_add(n as u64);
        if written > max_bytes {
            return Err("archive entry is too large to extract safely".to_string());
        }
        budget.add(n as u64)?;
        writer
            .write_all(&buf[..n])
            .map_err(|e| format!("cannot write extracted file: {e}"))?;
    }
    Ok(written)
}

/// Turn an archive entry name into a relative path inside the destination.
/// Rejects absolute paths, drive letters, `..` segments and NUL bytes.
fn safe_relative_path(raw: &str) -> Result<PathBuf, String> {
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') || normalized.contains('\0') || normalized.contains(':') {
        return Err(format!("unsafe archive path '{raw}'"));
    }
    let mut path = PathBuf::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(format!("unsafe archive path '{raw}'"));
        }
        path.push(part);
    }
    if path.as_os_str().is_empty() {
        return Err(format!("empty archive path '{raw}'"));
    }
    Ok(path)
}

// ---------------------------------------------------------------------------
// ZIP
// ---------------------------------------------------------------------------

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn extract_zip(archive: &Path, dest: &Path) -> Result<(), String> {
    let mut file =
        File::open(archive).map_err(|e| format!("cannot open {}: {e}", archive.display()))?;
    let len = file
        .metadata()
        .map_err(|e| format!("cannot read {}: {e}", archive.display()))?
        .len();
    if len < 22 {
        return Err("not a valid zip archive".to_string());
    }
    let tail_len = len.min(22 + 65_535);
    file.seek(SeekFrom::Start(len - tail_len))
        .map_err(|e| format!("cannot read zip archive: {e}"))?;
    let mut tail = vec![0u8; tail_len as usize];
    file.read_exact(&mut tail)
        .map_err(|e| format!("cannot read zip archive: {e}"))?;
    let mut eocd = None;
    for index in (0..tail.len().saturating_sub(21)).rev() {
        if tail[index..index + 4] == [0x50, 0x4b, 0x05, 0x06] {
            let comment_len = read_u16(&tail, index + 20).unwrap_or(0) as usize;
            if index + 22 + comment_len == tail.len() {
                eocd = Some(index);
                break;
            }
        }
    }
    let eocd = eocd.ok_or_else(|| "not a valid zip archive (end record missing)".to_string())?;
    let entries = read_u16(&tail, eocd + 10).unwrap_or(0) as usize;
    let cd_size = read_u32(&tail, eocd + 12).unwrap_or(0) as u64;
    let cd_offset = read_u32(&tail, eocd + 16).unwrap_or(0) as u64;
    if entries == usize::MAX || cd_size == u32::MAX as u64 || cd_offset == u32::MAX as u64 {
        return Err("ZIP64 archives are not supported".to_string());
    }
    if entries > MAX_ZIP_ENTRIES {
        return Err("zip archive has too many entries".to_string());
    }
    if cd_size > MAX_ZIP_DIRECTORY_BYTES || cd_offset.saturating_add(cd_size) > len {
        return Err("zip central directory is invalid".to_string());
    }
    file.seek(SeekFrom::Start(cd_offset))
        .map_err(|e| format!("cannot read zip archive: {e}"))?;
    let mut cd = vec![0u8; cd_size as usize];
    file.read_exact(&mut cd)
        .map_err(|e| format!("cannot read zip archive: {e}"))?;
    let mut budget = ByteBudget::new(MAX_TOTAL_BYTES);
    let mut pos = 0usize;
    let mut seen = 0usize;
    while pos + 46 <= cd.len() && seen < entries {
        if cd[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] {
            return Err("zip central directory entry is invalid".to_string());
        }
        let flags = read_u16(&cd, pos + 8).unwrap_or(0);
        let method = read_u16(&cd, pos + 10).unwrap_or(0);
        let expected_crc = read_u32(&cd, pos + 16).unwrap_or(0);
        let comp_size = read_u32(&cd, pos + 20).unwrap_or(0) as u64;
        let name_len = read_u16(&cd, pos + 28).unwrap_or(0) as usize;
        let extra_len = read_u16(&cd, pos + 30).unwrap_or(0) as usize;
        let comment_len = read_u16(&cd, pos + 32).unwrap_or(0) as usize;
        let external_attrs = read_u32(&cd, pos + 38).unwrap_or(0);
        let local_offset = read_u32(&cd, pos + 42).unwrap_or(0) as u64;
        let next = pos
            .checked_add(46 + name_len + extra_len + comment_len)
            .ok_or_else(|| "zip central directory entry is invalid".to_string())?;
        if next > cd.len() {
            return Err("zip central directory entry is invalid".to_string());
        }
        let name = String::from_utf8_lossy(&cd[pos + 46..pos + 46 + name_len]).into_owned();
        pos = next;
        seen += 1;
        if flags & 1 != 0 {
            return Err(format!("encrypted zip entry '{name}' is not supported"));
        }
        let unix_mode = external_attrs >> 16;
        let is_dir = name.ends_with('/') || name.ends_with('\\') || (unix_mode & 0o170000) == 0o040000;
        let is_symlink = (unix_mode & 0o170000) == 0o120000;
        if name.trim().is_empty() {
            continue;
        }
        let rel = match safe_relative_path(&name) {
            Ok(rel) => rel,
            Err(err) => {
                if is_dir {
                    continue;
                }
                return Err(err);
            }
        };
        let target = dest.join(&rel);
        if is_dir {
            fs::create_dir_all(&target)
                .map_err(|e| format!("cannot create {}: {e}", target.display()))?;
            continue;
        }
        if is_symlink {
            continue;
        }
        if method != 0 && method != 8 {
            return Err(format!("zip compression method {method} is not supported"));
        }
        // Local file header.
        file.seek(SeekFrom::Start(local_offset))
            .map_err(|e| format!("cannot read zip entry '{name}': {e}"))?;
        let mut header = [0u8; 30];
        file.read_exact(&mut header)
            .map_err(|e| format!("cannot read zip entry '{name}': {e}"))?;
        if header[0..4] != [0x50, 0x4b, 0x03, 0x04] {
            return Err(format!("zip entry '{name}' has an invalid local header"));
        }
        let local_name = read_u16(&header, 26).unwrap_or(0) as u64;
        let local_extra = read_u16(&header, 28).unwrap_or(0) as u64;
        let data_start = local_offset
            .saturating_add(30)
            .saturating_add(local_name)
            .saturating_add(local_extra);
        if data_start.saturating_add(comp_size) > len {
            return Err(format!("zip entry '{name}' data is out of range"));
        }
        file.seek(SeekFrom::Start(data_start))
            .map_err(|e| format!("cannot read zip entry '{name}': {e}"))?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        let mut out = File::create(&target)
            .map_err(|e| format!("cannot create {}: {e}", target.display()))?;
        let mut crc = Crc::new();
        let mut limited = (&mut file).take(comp_size);
        if method == 0 {
            written_copy_crc(&mut limited, &mut out, &mut crc, &mut budget)?;
        } else {
            let mut decoder = DeflateDecoder::new(limited);
            written_copy_crc(&mut decoder, &mut out, &mut crc, &mut budget)?;
        }
        out.flush()
            .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
        if crc.sum() != expected_crc {
            return Err(format!("zip entry '{name}' failed its CRC check"));
        }
    }
    Ok(())
}

fn written_copy_crc<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    crc: &mut Crc,
    budget: &mut ByteBudget,
) -> Result<u64, String> {
    let mut buf = [0u8; 64 * 1024];
    let mut written = 0u64;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("cannot read archive data: {e}"))?;
        if n == 0 {
            break;
        }
        written = written.saturating_add(n as u64);
        if written > MAX_ENTRY_BYTES {
            return Err("archive entry is too large to extract safely".to_string());
        }
        budget.add(n as u64)?;
        crc.update(&buf[..n]);
        writer
            .write_all(&buf[..n])
            .map_err(|e| format!("cannot write extracted file: {e}"))?;
    }
    Ok(written)
}

// ---------------------------------------------------------------------------
// TAR and GZIP
// ---------------------------------------------------------------------------

fn extract_tar<R: Read>(reader: &mut R, dest: &Path, depth: usize) -> Result<(), String> {
    if depth > MAX_TAR_DEPTH {
        return Err("tar archive is nested too deeply".to_string());
    }
    let mut budget = ByteBudget::new(MAX_TOTAL_BYTES);
    let mut pending_long_name: Option<String> = None;
    let mut pending_pax_path: Option<String> = None;
    let mut header = [0u8; 512];
    loop {
        let got = read_up_to(reader, &mut header).map_err(|e| format!("cannot read tar archive: {e}"))?;
        if got == 0 {
            break;
        }
        if got < 512 {
            if header[..got].iter().all(|b| *b == 0) {
                break;
            }
            return Err("tar header is truncated".to_string());
        }
        if header.iter().all(|b| *b == 0) {
            break;
        }
        let expected_sum = parse_octal(&header[148..156]);
        let mut unsigned_sum = 0u64;
        let mut signed_sum = 0i64;
        for (index, &byte) in header.iter().enumerate() {
            let value = if (148..156).contains(&index) { b' ' } else { byte };
            unsigned_sum += value as u64;
            signed_sum += (value as i8) as i64;
        }
        match expected_sum {
            Some(sum) if sum == unsigned_sum || sum as i64 == signed_sum => {}
            _ => return Err("tar header checksum is invalid".to_string()),
        }
        let mut name_bytes = &header[0..100];
        if let Some(pos) = name_bytes.iter().position(|b| *b == 0) {
            name_bytes = &name_bytes[..pos];
        }
        let name = String::from_utf8_lossy(name_bytes).into_owned();
        let mut prefix_bytes = &header[345..500];
        if let Some(pos) = prefix_bytes.iter().position(|b| *b == 0) {
            prefix_bytes = &prefix_bytes[..pos];
        }
        let prefix = String::from_utf8_lossy(prefix_bytes).into_owned();
        let full_name = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let full_name = pending_pax_path
            .take()
            .or_else(|| pending_long_name.take())
            .unwrap_or(full_name);
        let size = parse_tar_size(&header[124..136])
            .ok_or_else(|| "tar entry has an invalid size".to_string())?;
        let typeflag = header[156] as char;
        let padded = size.saturating_add(511) / 512 * 512;
        match typeflag {
            'L' => {
                if size > 64 * 1024 {
                    return Err("tar long name is too large".to_string());
                }
                let mut data = vec![0u8; size as usize];
                reader
                    .read_exact(&mut data)
                    .map_err(|e| format!("cannot read tar archive: {e}"))?;
                skip_exact(reader, padded.saturating_sub(size))
                    .map_err(|e| format!("cannot read tar archive: {e}"))?;
                pending_long_name = Some(
                    String::from_utf8_lossy(&data)
                        .trim_end_matches('\0')
                        .to_string(),
                );
            }
            'x' => {
                if size > 64 * 1024 {
                    return Err("tar extended header is too large".to_string());
                }
                let mut data = vec![0u8; size as usize];
                reader
                    .read_exact(&mut data)
                    .map_err(|e| format!("cannot read tar archive: {e}"))?;
                skip_exact(reader, padded.saturating_sub(size))
                    .map_err(|e| format!("cannot read tar archive: {e}"))?;
                if let Some(path) = parse_pax_path(&data) {
                    pending_pax_path = Some(path);
                }
            }
            'g' | 'X' => {
                skip_exact(reader, padded).map_err(|e| format!("cannot read tar archive: {e}"))?;
            }
            '0' | '\0' | '7' => {
                let rel = safe_relative_path(&full_name)?;
                let target = dest.join(&rel);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
                }
                let mut out = File::create(&target)
                    .map_err(|e| format!("cannot create {}: {e}", target.display()))?;
                if size > MAX_ENTRY_BYTES {
                    return Err("archive entry is too large to extract safely".to_string());
                }
                let mut limited = reader.take(size);
                copy_limited(&mut limited, &mut out, &mut budget, MAX_ENTRY_BYTES)?;
                out.flush()
                    .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
                skip_exact(reader, padded.saturating_sub(size))
                    .map_err(|e| format!("cannot read tar archive: {e}"))?;
            }
            '5' => {
                let rel = if full_name.ends_with('/') {
                    safe_relative_path(full_name.trim_end_matches('/'))?
                } else {
                    safe_relative_path(&full_name)?
                };
                let target = dest.join(rel);
                fs::create_dir_all(&target)
                    .map_err(|e| format!("cannot create {}: {e}", target.display()))?;
                skip_exact(reader, padded).map_err(|e| format!("cannot read tar archive: {e}"))?;
            }
            _ => {
                skip_exact(reader, padded).map_err(|e| format!("cannot read tar archive: {e}"))?;
            }
        }
    }
    Ok(())
}

/// Read the `path=` record from a PAX extended header (POSIX.1-2001).
fn parse_pax_path(data: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(data);
    let mut rest = text.as_ref();
    while !rest.is_empty() {
        let space = rest.find(' ')?;
        let len: usize = rest[..space].parse().ok()?;
        if len == 0 || len > rest.len() || len <= space {
            break;
        }
        let record = &rest[..len];
        let body = record[space + 1..].trim_end_matches('\n');
        if let Some(value) = body.strip_prefix("path=") {
            return Some(value.to_string());
        }
        rest = &rest[len..];
    }
    None
}

fn parse_octal(field: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(field).ok()?;
    let trimmed = text.trim_matches(|c: char| c == '\0' || c == ' ');
    if trimmed.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(trimmed, 8).ok()
}

fn parse_tar_size(field: &[u8]) -> Option<u64> {
    if field.first().is_some_and(|b| b & 0x80 != 0) {
        let mut value = 0u64;
        for (index, &byte) in field.iter().enumerate() {
            let b = if index == 0 { byte & 0x7f } else { byte };
            value = value.checked_mul(256)?.checked_add(b as u64)?;
        }
        return Some(value);
    }
    parse_octal(field)
}

fn read_up_to<R: Read>(reader: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut total = 0usize;
    while total < buf.len() {
        let n = reader.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(total)
}

fn skip_exact<R: Read>(reader: &mut R, mut bytes: u64) -> io::Result<()> {
    let mut buf = [0u8; 8192];
    while bytes > 0 {
        let want = (bytes as usize).min(buf.len());
        let n = reader.read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected end of archive",
            ));
        }
        bytes -= n as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::{DeflateEncoder, GzEncoder};

    fn make_zip(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data, deflate) in files {
            let offset = out.len() as u32;
            let mut payload = data.to_vec();
            let method = if *deflate {
                let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
                encoder.write_all(data).unwrap();
                payload = encoder.finish().unwrap();
                8u16
            } else {
                0u16
            };
            let mut crc = Crc::new();
            crc.update(data);
            out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.sum().to_le_bytes());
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
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.sum().to_le_bytes());
            central.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn tar_header(name: &str, size: usize, typeflag: u8) -> [u8; 512] {
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..107].copy_from_slice(b"0000644");
        header[108..115].copy_from_slice(b"0000000");
        header[116..123].copy_from_slice(b"0000000");
        let size_text = format!("{:011o}", size);
        header[124..135].copy_from_slice(size_text.as_bytes());
        header[136] = 0;
        header[148..156].fill(b' ');
        header[156] = typeflag;
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let sum: u64 = header.iter().map(|b| *b as u64).sum();
        let sum_text = format!("{:06o}\0 ", sum);
        header[148..156].copy_from_slice(sum_text.as_bytes());
        header
    }

    fn make_tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar = Vec::new();
        for (name, data) in files {
            tar.extend_from_slice(&tar_header(name, data.len(), b'0'));
            tar.extend_from_slice(data);
            let pad = (512 - data.len() % 512) % 512;
            tar.extend(std::iter::repeat_n(0u8, pad));
        }
        tar.extend(std::iter::repeat_n(0u8, 1024));
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&tar).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn extracts_zip_with_stored_and_deflated_entries() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("pack.zip");
        let bytes = make_zip(&[
            ("folder/hello.txt", b"hello world", false),
            ("folder/nested/data.bin", &[7u8; 4096], true),
        ]);
        fs::write(&archive, bytes).unwrap();
        let out = extract_archive(&archive, dir.path()).unwrap();
        assert_eq!(out, dir.path().join("pack"));
        assert_eq!(
            fs::read(out.join("folder").join("hello.txt")).unwrap(),
            b"hello world"
        );
        assert_eq!(
            fs::read(out.join("folder").join("nested").join("data.bin")).unwrap(),
            vec![7u8; 4096]
        );
    }

    #[test]
    fn rejects_zip_path_traversal_and_existing_targets() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("evil.zip");
        fs::write(&archive, make_zip(&[("../escape.txt", b"bad", false)])).unwrap();
        assert!(extract_archive(&archive, dir.path()).is_err());
        assert!(!dir.path().join("escape.txt").exists());
        assert!(!dir.path().join("evil").exists());

        let good = dir.path().join("good.zip");
        fs::write(&good, make_zip(&[("a.txt", b"ok", false)])).unwrap();
        assert!(extract_archive(&good, dir.path()).is_ok());
        assert!(extract_archive(&good, dir.path()).is_err());
    }

    #[test]
    fn extracts_tar_gz_and_single_gz() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("bundle.tar.gz");
        fs::write(&archive, make_tar_gz(&[("docs/readme.txt", b"tar data")])).unwrap();
        let out = extract_archive(&archive, dir.path()).unwrap();
        assert_eq!(out, dir.path().join("bundle"));
        assert_eq!(
            fs::read(out.join("docs").join("readme.txt")).unwrap(),
            b"tar data"
        );

        let gz = dir.path().join("notes.txt.gz");
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(b"plain text").unwrap();
        fs::write(&gz, encoder.finish().unwrap()).unwrap();
        let out = extract_archive(&gz, dir.path()).unwrap();
        assert_eq!(out, dir.path().join("notes.txt"));
        assert_eq!(fs::read(out).unwrap(), b"plain text");
    }

    #[test]
    fn archive_kinds_and_stems_are_case_insensitive() {
        assert_eq!(archive_kind("A.ZIP"), Some(ArchiveKind::Zip));
        assert_eq!(archive_kind("x.TAR.GZ"), Some(ArchiveKind::TarGz));
        assert_eq!(archive_kind("x.TGZ"), Some(ArchiveKind::TarGz));
        assert_eq!(archive_kind("x.tar"), Some(ArchiveKind::Tar));
        assert_eq!(archive_kind("x.gz"), Some(ArchiveKind::Gzip));
        assert_eq!(archive_kind("x.rar"), None);
        assert_eq!(output_stem("bundle.tar.gz"), "bundle");
        assert_eq!(output_stem("pack.zip"), "pack");
        assert!(safe_relative_path("a/../b").is_err());
        assert!(safe_relative_path("/abs").is_err());
        assert!(safe_relative_path("C:/win").is_err());
        assert_eq!(safe_relative_path("a/b.txt").unwrap(), PathBuf::from("a/b.txt"));
    }
}
