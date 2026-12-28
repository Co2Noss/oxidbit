//! Read-only `.torrent` metadata summary used by the pre-add safety check.

use std::collections::BTreeMap;

const MAX_DEPTH: usize = 32;
const MAX_COLLECTION: usize = 200_000;
const MAX_STRING_BYTES: usize = 4 * 1024 * 1024;

/// One file listed in a torrent's `info` dictionary.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TorrentMetaFile {
    /// Relative path inside the torrent (includes the torrent folder for multi-file torrents).
    pub path: String,
    pub length: u64,
}

/// The fields a torrent client needs to compare a `.torrent` file with its source.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TorrentMetaSummary {
    pub name: String,
    pub files: Vec<TorrentMetaFile>,
    pub trackers: Vec<String>,
    pub web_seeds: Vec<String>,
}

impl TorrentMetaSummary {
    pub fn total_bytes(&self) -> u64 {
        self.files
            .iter()
            .fold(0u64, |sum, file| sum.saturating_add(file.length))
    }
}

#[derive(Debug)]
enum BencodeValue {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<BencodeValue>),
    Dict(BTreeMap<Vec<u8>, BencodeValue>),
}

struct BencodeParser<'a> {
    data: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> BencodeParser<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            depth: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<BencodeValue, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("torrent metadata is nested too deeply".into());
        }
        let result = match self.peek() {
            Some(b'i') => self.parse_int().map(BencodeValue::Int),
            Some(b'l') => self.parse_list(),
            Some(b'd') => self.parse_dict(),
            Some(b'0'..=b'9') => self.read_bytes().map(BencodeValue::Bytes),
            _ => Err("invalid bencode value".into()),
        };
        self.depth -= 1;
        result
    }

    fn parse_int(&mut self) -> Result<i64, String> {
        if self.peek() != Some(b'i') {
            return Err("expected bencode integer".into());
        }
        self.pos += 1;
        let start = self.pos;
        let end = self.data[start..]
            .iter()
            .position(|&b| b == b'e')
            .map(|offset| start + offset)
            .ok_or_else(|| "unterminated bencode integer".to_string())?;
        let text = std::str::from_utf8(&self.data[start..end])
            .map_err(|_| "invalid bencode integer".to_string())?;
        if text.is_empty() {
            return Err("empty bencode integer".into());
        }
        let value = text
            .parse::<i64>()
            .map_err(|_| "invalid bencode integer".to_string())?;
        self.pos = end + 1;
        Ok(value)
    }

    fn read_byte_len(&mut self) -> Result<usize, String> {
        let start = self.pos;
        let mut len: usize = 0;
        let mut digits = 0usize;
        while let Some(&b) = self.data.get(self.pos) {
            if b.is_ascii_digit() {
                len = len
                    .checked_mul(10)
                    .and_then(|v| v.checked_add((b - b'0') as usize))
                    .ok_or_else(|| "bencode string is too large".to_string())?;
                digits += 1;
                if digits > 10 {
                    return Err("bencode string is too large".into());
                }
                self.pos += 1;
            } else if b == b':' {
                break;
            } else {
                return Err(format!("invalid bencode string length at byte {start}"));
            }
        }
        if digits == 0 || self.data.get(self.pos) != Some(&b':') {
            return Err(format!("invalid bencode string length at byte {start}"));
        }
        self.pos += 1;
        Ok(len)
    }

    fn read_bytes(&mut self) -> Result<Vec<u8>, String> {
        let len = self.read_byte_len()?;
        if len > MAX_STRING_BYTES {
            return Err("bencode string field is too large".into());
        }
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| "bencode string is too large".to_string())?;
        if end > self.data.len() {
            return Err(format!("truncated bencode string at byte {}", self.pos));
        }
        let bytes = self.data[self.pos..end].to_vec();
        self.pos = end;
        Ok(bytes)
    }

    fn parse_list(&mut self) -> Result<BencodeValue, String> {
        if self.peek() != Some(b'l') {
            return Err("expected bencode list".into());
        }
        self.pos += 1;
        let mut items = Vec::new();
        loop {
            match self.peek() {
                Some(b'e') => {
                    self.pos += 1;
                    return Ok(BencodeValue::List(items));
                }
                Some(_) => {
                    if items.len() >= MAX_COLLECTION {
                        return Err("bencode list is too large".into());
                    }
                    items.push(self.parse_value()?);
                }
                None => return Err("unterminated bencode list".into()),
            }
        }
    }

    fn skip_value(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("torrent metadata is nested too deeply".into());
        }
        let result = match self.peek() {
            Some(b'i') => self.parse_int().map(|_| ()),
            Some(b'0'..=b'9') => {
                // Skip the string payload without copying it into memory.
                self.skip_bytes()
            }
            Some(b'l') => {
                self.pos += 1;
                loop {
                    match self.peek() {
                        Some(b'e') => {
                            self.pos += 1;
                            break Ok(());
                        }
                        Some(_) => self.skip_value()?,
                        None => break Err("unterminated bencode list".into()),
                    }
                }
            }
            Some(b'd') => {
                self.pos += 1;
                loop {
                    match self.peek() {
                        Some(b'e') => {
                            self.pos += 1;
                            break Ok(());
                        }
                        Some(b'0'..=b'9') => {
                            self.skip_bytes()?;
                            self.skip_value()?;
                        }
                        _ => break Err("invalid bencode dictionary".into()),
                    }
                }
            }
            _ => Err("invalid bencode value".into()),
        };
        self.depth -= 1;
        result
    }

    fn skip_bytes(&mut self) -> Result<(), String> {
        let len = self.read_byte_len()?;
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| "bencode string is too large".to_string())?;
        if end > self.data.len() {
            return Err("truncated bencode string".into());
        }
        self.pos = end;
        Ok(())
    }

    fn parse_dict(&mut self) -> Result<BencodeValue, String> {
        if self.peek() != Some(b'd') {
            return Err("expected bencode dictionary".into());
        }
        self.pos += 1;
        let mut entries = BTreeMap::new();
        loop {
            match self.peek() {
                Some(b'e') => {
                    self.pos += 1;
                    return Ok(BencodeValue::Dict(entries));
                }
                Some(b'0'..=b'9') => {
                    if entries.len() >= MAX_COLLECTION {
                        return Err("bencode dictionary is too large".into());
                    }
                    let key = self.read_bytes()?;
                    // Piece hashes and signatures can be megabytes and are not
                    // part of the safety summary. Skip them without copying.
                    if key == b"pieces" || key == b"piece layers" || key == b"signature" {
                        self.skip_value()?;
                    } else {
                        let value = self.parse_value()?;
                        entries.insert(key, value);
                    }
                }
                _ => return Err("invalid bencode dictionary".into()),
            }
        }
    }
}

fn dict_get<'a>(dict: &'a BTreeMap<Vec<u8>, BencodeValue>, key: &[u8]) -> Option<&'a BencodeValue> {
    dict.get(key)
}

fn bytes_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_string()
}

fn value_text(value: Option<&BencodeValue>) -> Option<String> {
    match value {
        Some(BencodeValue::Bytes(bytes)) => {
            let text = bytes_text(bytes);
            (!text.is_empty()).then_some(text)
        }
        _ => None,
    }
}

fn push_unique(target: &mut Vec<String>, value: String) {
    if !value.is_empty() && !target.iter().any(|item| item == &value) {
        target.push(value);
    }
}

fn collect_text_list(value: Option<&BencodeValue>, target: &mut Vec<String>) {
    match value {
        Some(BencodeValue::Bytes(_)) => {
            if let Some(text) = value_text(value) {
                push_unique(target, text);
            }
        }
        Some(BencodeValue::List(items)) => {
            for item in items {
                if let Some(text) = value_text(Some(item)) {
                    push_unique(target, text);
                }
            }
        }
        _ => {}
    }
}

fn file_path(value: Option<&BencodeValue>) -> String {
    match value {
        Some(BencodeValue::List(parts)) => parts
            .iter()
            .filter_map(|part| value_text(Some(part)))
            .collect::<Vec<_>>()
            .join("/"),
        Some(BencodeValue::Bytes(_)) => value_text(value).unwrap_or_default(),
        _ => String::new(),
    }
}

/// Parse the parts of a `.torrent` file used to compare content and origin.
/// This does not hash pieces and does not trust file names; the engine validates
/// the metadata separately before any download starts.
pub fn parse_torrent_summary(bytes: &[u8]) -> Result<TorrentMetaSummary, String> {
    if bytes.is_empty() {
        return Err("torrent metadata is empty".into());
    }
    let mut parser = BencodeParser::new(bytes);
    let root = parser.parse_value()?;
    if parser.pos != bytes.len() {
        return Err("torrent metadata has trailing bytes".into());
    }
    let BencodeValue::Dict(root) = root else {
        return Err("torrent metadata is not a dictionary".into());
    };
    let Some(BencodeValue::Dict(info)) = dict_get(&root, b"info") else {
        return Err("torrent metadata has no info dictionary".into());
    };

    let name = value_text(dict_get(info, b"name.utf-8"))
        .or_else(|| value_text(dict_get(info, b"name")))
        .unwrap_or_else(|| "Unnamed torrent".to_string());

    let mut files = Vec::new();
    if let Some(BencodeValue::List(items)) = dict_get(info, b"files") {
        for item in items {
            let BencodeValue::Dict(file) = item else {
                continue;
            };
            let length = match dict_get(file, b"length") {
                Some(BencodeValue::Int(value)) if *value >= 0 => *value as u64,
                _ => continue,
            };
            let relative = file_path(
                dict_get(file, b"path.utf-8").or_else(|| dict_get(file, b"path")),
            );
            let path = if relative.is_empty() {
                name.clone()
            } else {
                format!("{name}/{relative}")
            };
            files.push(TorrentMetaFile { path, length });
        }
    } else if let Some(BencodeValue::Int(length)) = dict_get(info, b"length") {
        if *length >= 0 {
            files.push(TorrentMetaFile {
                path: name.clone(),
                length: *length as u64,
            });
        }
    }

    let mut trackers = Vec::new();
    if let Some(text) = value_text(dict_get(&root, b"announce")) {
        push_unique(&mut trackers, text);
    }
    if let Some(BencodeValue::List(tiers)) = dict_get(&root, b"announce-list") {
        for tier in tiers {
            if let BencodeValue::List(items) = tier {
                for item in items {
                    if let Some(text) = value_text(Some(item)) {
                        push_unique(&mut trackers, text);
                    }
                }
            }
        }
    }

    let mut web_seeds = Vec::new();
    collect_text_list(dict_get(&root, b"url-list"), &mut web_seeds);
    collect_text_list(dict_get(&root, b"httpseeds"), &mut web_seeds);

    Ok(TorrentMetaSummary {
        name,
        files,
        trackers,
        web_seeds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes_bencode(value: &[u8]) -> Vec<u8> {
        let mut out = format!("{}:", value.len()).into_bytes();
        out.extend_from_slice(value);
        out
    }

    fn dict_bencode(entries: &[(&[u8], Vec<u8>)]) -> Vec<u8> {
        let mut out = vec![b'd'];
        for (key, value) in entries {
            out.extend_from_slice(&bytes_bencode(key));
            out.extend_from_slice(value);
        }
        out.push(b'e');
        out
    }

    #[test]
    fn parses_single_file_summary_and_skips_piece_bytes() {
        let info = dict_bencode(&[
            (b"length", b"i1234e".to_vec()),
            (b"name", bytes_bencode(b"Show.S01E01.mkv")),
            (b"piece length", b"i16384e".to_vec()),
            (b"pieces", bytes_bencode(&[b'x'; 20])),
        ]);
        let root = dict_bencode(&[
            (b"announce", bytes_bencode(b"udp://tracker.example:1337/announce")),
            (b"info", info),
            (b"url-list", bytes_bencode(b"https://seed.example/file")),
        ]);
        let summary = parse_torrent_summary(&root).unwrap();
        assert_eq!(summary.name, "Show.S01E01.mkv");
        assert_eq!(summary.files.len(), 1);
        assert_eq!(summary.files[0].path, "Show.S01E01.mkv");
        assert_eq!(summary.files[0].length, 1234);
        assert_eq!(summary.trackers, vec!["udp://tracker.example:1337/announce"]);
        assert_eq!(summary.web_seeds, vec!["https://seed.example/file"]);
        assert_eq!(summary.total_bytes(), 1234);
    }

    #[test]
    fn parses_multi_file_summary_with_tiers_and_multiple_web_seeds() {
        let file_one = dict_bencode(&[
            (b"length", b"i10e".to_vec()),
            (b"path", b"l8:Season 15:a.mkve".to_vec()),
        ]);
        let file_two = dict_bencode(&[
            (b"length", b"i20e".to_vec()),
            (b"path.utf-8", b"l6:Extras8:info.pdfe".to_vec()),
        ]);
        let mut files = vec![b'l'];
        files.extend_from_slice(&file_one);
        files.extend_from_slice(&file_two);
        files.push(b'e');
        let info = dict_bencode(&[
            (b"files", files),
            (b"name", bytes_bencode(b"Season Pack")),
            (b"piece length", b"i16384e".to_vec()),
            (b"pieces", bytes_bencode(&[b'a'; 20])),
        ]);
        let mut announce_list = Vec::from(*b"ll");
        announce_list.extend_from_slice(&bytes_bencode(b"https://a.example/announce"));
        announce_list.push(b'e');
        announce_list.push(b'l');
        announce_list.extend_from_slice(&bytes_bencode(b"udp://b.example:80/announce"));
        announce_list.extend_from_slice(&bytes_bencode(b"https://a.example/announce"));
        announce_list.extend_from_slice(b"ee");
        let mut url_list = Vec::from(*b"l");
        url_list.extend_from_slice(&bytes_bencode(b"https://seed1.example/a"));
        url_list.extend_from_slice(&bytes_bencode(b"https://seed2.example/b"));
        url_list.push(b'e');
        let root = dict_bencode(&[
            (b"announce", bytes_bencode(b"https://a.example/announce")),
            (b"announce-list", announce_list),
            (b"info", info),
            (b"url-list", url_list),
        ]);
        let summary = parse_torrent_summary(&root).unwrap();
        assert_eq!(summary.name, "Season Pack");
        assert_eq!(
            summary.files,
            vec![
                TorrentMetaFile {
                    path: "Season Pack/Season 1/a.mkv".into(),
                    length: 10
                },
                TorrentMetaFile {
                    path: "Season Pack/Extras/info.pdf".into(),
                    length: 20
                }
            ]
        );
        assert_eq!(
            summary.trackers,
            vec![
                "https://a.example/announce",
                "udp://b.example:80/announce"
            ]
        );
        assert_eq!(
            summary.web_seeds,
            vec!["https://seed1.example/a", "https://seed2.example/b"]
        );
        assert_eq!(summary.total_bytes(), 30);
    }

    #[test]
    fn rejects_bad_or_truncated_torrent_metadata() {
        assert!(parse_torrent_summary(b"").is_err());
        assert!(parse_torrent_summary(b"not bencode").is_err());
        assert!(parse_torrent_summary(b"d4:infoi1ee").is_err());
        assert!(parse_torrent_summary(b"d4:infod4:name1:aee trailing").is_err());
        assert!(parse_torrent_summary(b"d4:infod6:lengthi1ee").is_err());
        // Missing info dictionary.
        assert!(parse_torrent_summary(b"d4:name4:teste").is_err());
    }
}
