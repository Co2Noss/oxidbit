//! IP range sets, PeerBlock/PeerGuardian P2P list parsing, and canonical export.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

use flate2::read::MultiGzDecoder;

/// Decompressed list size cap (1.2 GB). Some merged P2P lists carry very long
/// descriptions; this still lets them load while stopping decompression bombs.
pub const MAX_DECOMPRESSED_BYTES: u64 = 1_200_000_000;
/// Plain list size cap (512 MB).
pub const MAX_PLAIN_BYTES: u64 = 512_000_000;

/// A set of IPv4 and IPv6 ranges. Ranges are inclusive and kept sorted and merged.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IpRangeSet {
    pub v4: Vec<(u32, u32)>,
    pub v6: Vec<(u128, u128)>,
}

/// Summary of one parsed list.
#[derive(Clone, Debug, Default)]
pub struct ParsedList {
    pub ranges: IpRangeSet,
    pub lines_total: u64,
    pub matched_lines: u64,
    pub skipped_lines: u64,
}

impl IpRangeSet {
    pub fn is_empty(&self) -> bool {
        self.v4.is_empty() && self.v6.is_empty()
    }

    pub fn len(&self) -> usize {
        self.v4.len() + self.v6.len()
    }

    pub fn insert(&mut self, start: IpAddr, end: IpAddr) {
        match (start, end) {
            (IpAddr::V4(a), IpAddr::V4(b)) => {
                let (mut lo, mut hi) = (u32::from(a), u32::from(b));
                if lo > hi {
                    std::mem::swap(&mut lo, &mut hi);
                }
                self.v4.push((lo, hi));
            }
            (IpAddr::V6(a), IpAddr::V6(b)) => {
                let (mut lo, mut hi) = (u128::from(a), u128::from(b));
                if lo > hi {
                    std::mem::swap(&mut lo, &mut hi);
                }
                self.v6.push((lo, hi));
            }
            _ => {}
        }
    }

    /// Sort and merge overlapping or adjacent ranges.
    pub fn merge(&mut self) {
        merge_pairs(&mut self.v4);
        merge_pairs(&mut self.v6);
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(a) => {
                let x = u32::from(a);
                let idx = self.v4.partition_point(|&(start, _)| start <= x);
                idx > 0 && x <= self.v4[idx - 1].1
            }
            IpAddr::V6(a) => {
                let x = u128::from(a);
                let idx = self.v6.partition_point(|&(start, _)| start <= x);
                idx > 0 && x <= self.v6[idx - 1].1
            }
        }
    }

    /// Union of many sets, sorted and merged.
    ///
    /// Normalized sets are merged with a k-way merge in `O(total log k)` time
    /// without copying every range into one array first. Sets with unsorted
    /// public fields fall back to the reference concatenate-and-sort path.
    pub fn union_all<'a>(sets: impl IntoIterator<Item = &'a IpRangeSet>) -> IpRangeSet {
        let sets: Vec<&IpRangeSet> = sets.into_iter().collect();
        let sorted = sets
            .iter()
            .all(|set| is_sorted_pairs(&set.v4) && is_sorted_pairs(&set.v6));
        if !sorted {
            let mut out = IpRangeSet::default();
            for set in sets {
                out.v4.extend_from_slice(&set.v4);
                out.v6.extend_from_slice(&set.v6);
            }
            out.merge();
            return out;
        }
        let v4_sets: Vec<&[(u32, u32)]> = sets.iter().map(|set| set.v4.as_slice()).collect();
        let v6_sets: Vec<&[(u128, u128)]> = sets.iter().map(|set| set.v6.as_slice()).collect();
        IpRangeSet {
            v4: kway_union(&v4_sets),
            v6: kway_union(&v6_sets),
        }
    }

    /// FNV-1a hash over the merged ranges, for change detection.
    pub fn content_hash(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut feed = |bytes: &[u8]| {
            for b in bytes {
                hash ^= *b as u64;
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        feed(&(self.v4.len() as u64).to_le_bytes());
        for &(a, b) in &self.v4 {
            feed(&a.to_le_bytes());
            feed(&b.to_le_bytes());
        }
        feed(&(self.v6.len() as u64).to_le_bytes());
        for &(a, b) in &self.v6 {
            feed(&a.to_le_bytes());
            feed(&b.to_le_bytes());
        }
        hash
    }

    /// Write the canonical P2P form accepted by OxidBit's engine and PeerBlock:
    /// one `name:start-end` line per merged range.
    pub fn write_p2p<W: Write>(&self, w: &mut W) -> std::io::Result<()> {
        for &(a, b) in &self.v4 {
            writeln!(w, "oxidbit:{}-{}", Ipv4Addr::from(a), Ipv4Addr::from(b))?;
        }
        for &(a, b) in &self.v6 {
            writeln!(w, "oxidbit6:{}-{}", Ipv6Addr::from(a), Ipv6Addr::from(b))?;
        }
        Ok(())
    }
}

fn is_sorted_pairs<T: Ord + Copy>(pairs: &[(T, T)]) -> bool {
    pairs.iter().all(|&(start, end)| start <= end)
        && pairs.windows(2).all(|pair| pair[0].0 <= pair[1].0)
}

fn kway_union<T: Ord + Copy + Into<u128> + TryFrom<u128>>(sets: &[&[(T, T)]]) -> Vec<(T, T)> {
    let total: usize = sets.iter().map(|set| set.len()).sum();
    let mut out: Vec<(T, T)> = Vec::with_capacity(total);
    let mut heap: BinaryHeap<Reverse<(T, T, usize)>> = BinaryHeap::new();
    let mut cursors = vec![0usize; sets.len()];
    for (index, set) in sets.iter().enumerate() {
        if let Some(&(start, end)) = set.first() {
            heap.push(Reverse((start, end, index)));
            cursors[index] = 1;
        }
    }
    while let Some(Reverse((start, end, index))) = heap.pop() {
        if let Some(&(next_start, next_end)) = sets[index].get(cursors[index]) {
            cursors[index] += 1;
            heap.push(Reverse((next_start, next_end, index)));
        }
        if let Some(last) = out.last_mut() {
            let last_end: u128 = last.1.into();
            let start_n: u128 = start.into();
            if start_n <= last_end.saturating_add(1) {
                let end_n: u128 = end.into();
                if end_n > last_end {
                    if let Ok(value) = T::try_from(end_n) {
                        last.1 = value;
                    }
                }
                continue;
            }
        }
        out.push((start, end));
    }
    out
}

fn merge_pairs<T: Ord + Copy + Into<u128> + TryFrom<u128>>(pairs: &mut Vec<(T, T)>) {
    if pairs.len() < 2 {
        return;
    }
    pairs.sort_unstable();
    let mut out: Vec<(T, T)> = Vec::with_capacity(pairs.len());
    for &(start, end) in pairs.iter() {
        if let Some(last) = out.last_mut() {
            let last_end: u128 = last.1.into();
            let start_n: u128 = start.into();
            if start_n <= last_end.saturating_add(1) {
                let end_n: u128 = end.into();
                if end_n > last_end {
                    if let Ok(v) = T::try_from(end_n) {
                        last.1 = v;
                    }
                }
                continue;
            }
        }
        out.push((start, end));
    }
    *pairs = out;
}

fn parse_v4(text: &str) -> Option<u32> {
    Ipv4Addr::from_str(text).ok().map(u32::from)
}

fn parse_v6(text: &str) -> Option<u128> {
    Ipv6Addr::from_str(text).ok().map(u128::from)
}

fn cidr_range(token: &str) -> Option<(IpAddr, IpAddr)> {
    let (addr, prefix) = token.split_once('/')?;
    let prefix: u32 = prefix.trim().parse().ok()?;
    if let Some(v4) = parse_v4(addr.trim()) {
        if prefix > 32 {
            return None;
        }
        let mask = if prefix == 0 {
            0
        } else {
            u32::MAX << (32 - prefix)
        };
        let start = v4 & mask;
        let end = start | !mask;
        return Some((
            IpAddr::V4(Ipv4Addr::from(start)),
            IpAddr::V4(Ipv4Addr::from(end)),
        ));
    }
    if let Some(v6) = parse_v6(addr.trim()) {
        if prefix > 128 {
            return None;
        }
        let mask = if prefix == 0 {
            0
        } else {
            u128::MAX << (128 - prefix)
        };
        let start = v6 & mask;
        let end = start | !mask;
        return Some((
            IpAddr::V6(Ipv6Addr::from(start)),
            IpAddr::V6(Ipv6Addr::from(end)),
        ));
    }
    None
}

/// Parse one range token: `start-end`, `ip/prefix`, or a single IP.
pub fn parse_range_token(token: &str) -> Option<(IpAddr, IpAddr)> {
    let token = token.trim().trim_matches('"');
    if token.is_empty() {
        return None;
    }
    if token.contains('/') {
        return cidr_range(token);
    }
    if let Some((a, b)) = token.split_once('-') {
        let a = a.trim();
        let b = b.trim();
        if let (Some(start), Some(end)) = (parse_v4(a), parse_v4(b)) {
            return Some((
                IpAddr::V4(Ipv4Addr::from(start)),
                IpAddr::V4(Ipv4Addr::from(end)),
            ));
        }
        if let (Some(start), Some(end)) = (parse_v6(a), parse_v6(b)) {
            return Some((
                IpAddr::V6(Ipv6Addr::from(start)),
                IpAddr::V6(Ipv6Addr::from(end)),
            ));
        }
        return None;
    }
    if let Ok(ip) = IpAddr::from_str(token) {
        return Some((ip, ip));
    }
    None
}

/// Parse one PeerBlock/PeerGuardian line.
///
/// Supported forms:
/// * P2P: `Description:START-END` (descriptions may contain colons)
/// * CIDR or plain ranges, with or without a `Name:` prefix
/// * single IP addresses
/// * lines with a leading range followed by text (some maintained lists)
pub fn parse_line(line: &str) -> Option<(IpAddr, IpAddr)> {
    parse_line_inner(line).or_else(|| {
        // Some lists add an inline comment after whitespace: `Name:start-end # note`.
        // Try the line again without that tail if the direct parse failed.
        let mut cut = None;
        for (idx, ch) in line.char_indices() {
            if ch == '#'
                && idx > 0
                && line[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_whitespace)
            {
                cut = Some(idx);
                break;
            }
        }
        cut.and_then(|idx| parse_line_inner(line[..idx].trim_end()))
    })
}

fn parse_line_inner(line: &str) -> Option<(IpAddr, IpAddr)> {
    let line = line.trim().trim_start_matches('\u{feff}');
    if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
        return None;
    }
    // Whole line is a range, CIDR or single IP.
    if let Some(r) = parse_range_token(line) {
        return Some(r);
    }
    // Leading token is a range (for example "START-END Description:START-END").
    if let Some(first) = line.split_whitespace().next() {
        if let Some(r) = parse_range_token(first) {
            return Some(r);
        }
    }
    // P2P form: try every colon from the left; the first suffix that parses as a
    // range wins. This handles colons in descriptions and IPv6 addresses.
    for (idx, _) in line.match_indices(':') {
        let candidate = line[idx + 1..].trim();
        if candidate.is_empty() {
            continue;
        }
        if let Some(r) = parse_range_token(candidate) {
            return Some(r);
        }
    }
    None
}

/// Parse decompressed list text.
pub fn parse_text(text: &str) -> ParsedList {
    let mut set = IpRangeSet::default();
    let mut out = ParsedList::default();
    for line in text.lines() {
        out.lines_total += 1;
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            out.skipped_lines += 1;
            continue;
        }
        match parse_line(line) {
            Some((start, end)) => {
                out.matched_lines += 1;
                set.insert(start, end);
            }
            None => out.skipped_lines += 1,
        }
    }
    set.merge();
    out.ranges = set;
    out
}

/// Maximum bytes kept from one line. Longer lines are drained and skipped so
/// a single unterminated line cannot allocate a huge buffer.
const MAX_LINE_BYTES: usize = 1024 * 1024;

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_line: usize,
) -> Result<(usize, bool), String> {
    buf.clear();
    let mut total = 0usize;
    loop {
        let available = reader
            .fill_buf()
            .map_err(|e| format!("cannot read list: {e}"))?;
        if available.is_empty() {
            break;
        }
        let (chunk_len, has_newline) = match available.iter().position(|&b| b == b'\n') {
            Some(index) => (index + 1, true),
            None => (available.len(), false),
        };
        total = total.saturating_add(chunk_len);
        let room = max_line.saturating_sub(buf.len());
        let keep = chunk_len.min(room);
        if keep > 0 {
            buf.extend_from_slice(&available[..keep]);
        }
        reader.consume(chunk_len);
        if has_newline {
            break;
        }
    }
    Ok((total, total > max_line))
}

fn parse_reader<R: BufRead>(mut reader: R, max_bytes: u64) -> Result<ParsedList, String> {
    let mut set = IpRangeSet::default();
    let mut out = ParsedList::default();
    let mut buf: Vec<u8> = Vec::new();
    let mut total_bytes: u64 = 0;
    loop {
        // Read bytes rather than UTF-8 lines: one bad byte in a description
        // must not reject the whole list. Invalid sequences become U+FFFD.
        let (read, too_long) = read_bounded_line(&mut reader, &mut buf, MAX_LINE_BYTES)?;
        if read == 0 {
            break;
        }
        total_bytes = total_bytes.saturating_add(read as u64);
        if total_bytes > max_bytes {
            return Err("list is too large after decompression".to_string());
        }
        out.lines_total += 1;
        if too_long {
            out.skipped_lines += 1;
            continue;
        }
        let line = String::from_utf8_lossy(&buf);
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() || trimmed.starts_with('#') {
            out.skipped_lines += 1;
            continue;
        }
        match parse_line(trimmed) {
            Some((start, end)) => {
                out.matched_lines += 1;
                set.insert(start, end);
            }
            None => out.skipped_lines += 1,
        }
    }
    set.merge();
    out.ranges = set;
    Ok(out)
}

/// Parse a list from bytes. Gzip is detected by its magic bytes and decoded
/// automatically; plain P2P, CIDR and single-IP text is accepted too.
pub fn parse_bytes(bytes: &[u8]) -> Result<ParsedList, String> {
    if bytes.is_empty() {
        return Err("list is empty".to_string());
    }
    if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        let decoder = MultiGzDecoder::new(bytes);
        parse_reader(
            BufReader::new(decoder.take(MAX_DECOMPRESSED_BYTES + 1)),
            MAX_DECOMPRESSED_BYTES,
        )
    } else {
        if bytes.len() as u64 > MAX_PLAIN_BYTES {
            return Err("plain list is larger than 512 MB".to_string());
        }
        parse_reader(BufReader::new(bytes), MAX_PLAIN_BYTES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;

    #[test]
    fn parses_peerblock_p2p_variants() {
        let text = "\
# comment
Some Company:10.0.0.0-10.0.0.255
Detected AP2P on SILVER:SERVER GmbH:86.59.95.195-86.59.95.195
1.2.3.4-1.2.3.9 Leading range description
Trailing P2P range:9.9.9.9-9.9.9.9
OxidBit v6:2001:db8::1-2001:db8::ff
cidr line:192.168.10.0/24
198.51.100.7
not an ip line
";
        let parsed = parse_text(text);
        let ranges = &parsed.ranges;
        assert!(ranges.contains("10.0.0.5".parse().unwrap()));
        assert!(ranges.contains("86.59.95.195".parse().unwrap()));
        assert!(ranges.contains("1.2.3.4".parse().unwrap()));
        assert!(ranges.contains("9.9.9.9".parse().unwrap()));
        assert!(ranges.contains("2001:db8::80".parse().unwrap()));
        assert!(ranges.contains("192.168.10.77".parse().unwrap()));
        assert!(ranges.contains("198.51.100.7".parse().unwrap()));
        assert!(!ranges.contains("8.8.8.8".parse().unwrap()));
        assert_eq!(ranges.v4.len(), 6);
        assert_eq!(ranges.v6.len(), 1);
        assert!(parsed.skipped_lines >= 2);

        // Inline comment after whitespace and a non-UTF-8 byte must not drop ranges.
        let inline = parse_text("Name:45.33.10.0-45.33.10.9 # comment\n");
        assert!(inline.ranges.contains("45.33.10.5".parse().unwrap()));
        let mut raw = b"Bad\xff\xfeName:91.198.174.0-91.198.174.9\n".to_vec();
        raw.extend_from_slice(b"Host:45.33.11.0-45.33.11.9\n");
        let parsed = parse_bytes(&raw).unwrap();
        assert!(parsed.ranges.contains("91.198.174.5".parse().unwrap()));
        assert!(parsed.ranges.contains("45.33.11.5".parse().unwrap()));
    }

    #[test]
    fn merges_adjacent_and_overlapping_ranges() {
        let mut set = IpRangeSet::default();
        for (a, b) in [
            ("10.0.0.10", "10.0.0.20"),
            ("10.0.0.0", "10.0.0.5"),
            ("10.0.0.6", "10.0.0.9"),
            ("10.0.0.20", "10.0.0.30"),
            ("10.0.1.0", "10.0.1.5"),
        ] {
            set.insert(a.parse().unwrap(), b.parse().unwrap());
        }
        set.merge();
        assert_eq!(
            set.v4,
            vec![(0x0a000000, 0x0a00001e), (0x0a000100, 0x0a000105)]
        );
        assert!(set.contains("10.0.0.25".parse().unwrap()));
        assert!(!set.contains("10.0.0.31".parse().unwrap()));
    }

    #[test]
    fn parses_gzip_and_plain_bytes() {
        let text = "Test:192.0.2.0-192.0.2.255\nTest2:203.0.113.5-203.0.113.5\n";
        let plain = parse_bytes(text.as_bytes()).unwrap();
        assert_eq!(plain.ranges.len(), 2);

        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(text.as_bytes()).unwrap();
        let gz = encoder.finish().unwrap();
        let zipped = parse_bytes(&gz).unwrap();
        assert!(zipped.ranges.contains("192.0.2.9".parse().unwrap()));
        assert!(zipped.ranges.contains("203.0.113.5".parse().unwrap()));
        assert!(parse_bytes(&[]).is_err());
        assert!(parse_bytes(b"no ranges here").unwrap().ranges.is_empty());
    }

    #[test]
    fn union_all_matches_reference_merge() {
        fn reference(sets: &[IpRangeSet]) -> IpRangeSet {
            let mut out = IpRangeSet::default();
            for set in sets {
                out.v4.extend_from_slice(&set.v4);
                out.v6.extend_from_slice(&set.v6);
            }
            out.merge();
            out
        }

        fn set_from_ranges(v4: &[(&str, &str)], v6: &[(&str, &str)]) -> IpRangeSet {
            let mut set = IpRangeSet::default();
            for &(start, end) in v4 {
                set.insert(start.parse().unwrap(), end.parse().unwrap());
            }
            for &(start, end) in v6 {
                set.insert(start.parse().unwrap(), end.parse().unwrap());
            }
            set.merge();
            set
        }

        let sets = vec![
            set_from_ranges(
                &[
                    ("10.0.0.0", "10.0.0.10"),
                    ("10.0.0.20", "10.0.0.40"),
                    ("192.0.2.5", "192.0.2.5"),
                ],
                &[("2001:db8::", "2001:db8::ff")],
            ),
            set_from_ranges(
                &[
                    ("10.0.0.11", "10.0.0.19"),
                    ("10.0.0.40", "10.0.0.80"),
                    ("198.51.100.0", "198.51.100.255"),
                ],
                &[("2001:db8::100", "2001:db8::1ff")],
            ),
            set_from_ranges(
                &[("10.0.0.50", "10.0.0.60"), ("203.0.113.9", "203.0.113.20")],
                &[("2001:db8:1::", "2001:db8:1::ffff")],
            ),
            IpRangeSet::default(),
        ];
        let union = IpRangeSet::union_all(sets.iter());
        assert_eq!(union, reference(&sets));
        assert_eq!(
            union.v4,
            vec![
                (0x0a000000, 0x0a000050),
                (0xc0000205, 0xc0000205),
                (0xc6336400, 0xc63364ff),
                (0xcb007109, 0xcb007114),
            ]
        );
        assert_eq!(union.v6.len(), 2);

        // Deterministic pseudo-random sets exercise overlap, adjacency and many
        // sources against the simple reference implementation.
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 32) as u32
        };
        let mut random_sets = Vec::new();
        for _ in 0..12 {
            let mut set = IpRangeSet::default();
            for _ in 0..80 {
                let start = next() % 10_000;
                let end = start.saturating_add(next() % 40);
                set.insert(
                    IpAddr::V4(Ipv4Addr::from(start)),
                    IpAddr::V4(Ipv4Addr::from(end)),
                );
                let start6 = (next() as u128) << 64 | next() as u128;
                let end6 = start6.saturating_add((next() % 80) as u128);
                set.insert(
                    IpAddr::V6(Ipv6Addr::from(start6)),
                    IpAddr::V6(Ipv6Addr::from(end6)),
                );
            }
            set.merge();
            random_sets.push(set);
        }
        assert_eq!(
            IpRangeSet::union_all(random_sets.iter()),
            reference(&random_sets)
        );

        // Unsorted public fields still produce the same normalized union.
        let unsorted = IpRangeSet {
            v4: vec![(20, 30), (0, 5), (4, 10)],
            v6: vec![(50, 60), (10, 15)],
        };
        let sorted = set_from_ranges(&[("2.0.0.0", "2.0.0.5")], &[]);
        let union = IpRangeSet::union_all([&unsorted, &sorted]);
        assert_eq!(union.v4, vec![(0, 10), (20, 30), (0x02000000, 0x02000005)]);
        assert_eq!(union.v6, vec![(10, 15), (50, 60)]);
    }

    #[test]
    fn writes_librqbit_compatible_lines() {
        let mut set = IpRangeSet::default();
        set.insert("192.0.2.0".parse().unwrap(), "192.0.2.255".parse().unwrap());
        set.insert(
            "2001:db8::".parse().unwrap(),
            "2001:db8::ff".parse().unwrap(),
        );
        set.merge();
        let mut out = Vec::new();
        set.write_p2p(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(
            text,
            "oxidbit:192.0.2.0-192.0.2.255\noxidbit6:2001:db8::-2001:db8::ff\n"
        );
        let reparsed = parse_text(&text);
        assert_eq!(reparsed.ranges, set);
    }
}
