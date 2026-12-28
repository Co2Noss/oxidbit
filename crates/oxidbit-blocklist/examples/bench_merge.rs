//! Repeatable benchmark for `IpRangeSet::union_all` and canonical export.
//!
//! Run in release mode:
//! `cargo run --release -p oxidbit-blocklist --example bench_merge -- 1000000`
//!
//! The example builds four sorted IPv4 range sets with interleaved, partly
//! overlapping ranges (plus 1% IPv6 ranges), merges them with the same k-way
//! path used by blocklist refreshes, hashes the result and writes the canonical
//! P2P form to a sink. It does not touch the network or the user's config.

use std::hint::black_box;
use std::io;
use std::time::Instant;

use oxidbit_blocklist::IpRangeSet;

const SETS: usize = 4;
const V6_PERCENT: usize = 1;

fn main() {
    let requested = std::env::args()
        .nth(1)
        .and_then(|arg| arg.parse::<usize>().ok())
        .unwrap_or(1_000_000);
    let total_ranges = requested.clamp(SETS * 4, 1_000_000);
    if total_ranges != requested {
        println!("  requested {requested} ranges; clamped to {total_ranges} so IPv4 stays in u32");
    }
    let v6_count = ((total_ranges * V6_PERCENT) / 100).max(1);
    let v4_count = total_ranges - v6_count;

    println!(
        "OxidBit blocklist merge benchmark: {total_ranges} ranges in {SETS} sorted sets ({v4_count} IPv4, {v6_count} IPv6)"
    );

    let started = Instant::now();
    let sets = build_sets(v4_count, v6_count);
    let build_ms = started.elapsed().as_secs_f64() * 1000.0;
    let input_ranges: usize = sets.iter().map(IpRangeSet::len).sum();
    let input_v4: usize = sets.iter().map(|set| set.v4.len()).sum();
    let input_v6: usize = sets.iter().map(|set| set.v6.len()).sum();
    assert_eq!(input_v4 + input_v6, input_ranges);
    println!("  build sorted sets: {build_ms:.1} ms");

    let started = Instant::now();
    let merged = IpRangeSet::union_all(sets.iter());
    let merge_secs = started.elapsed().as_secs_f64();
    let merge_ms = merge_secs * 1000.0;
    black_box(&merged);
    println!(
        "  union_all: {merge_ms:.1} ms ({input_ranges} -> {} ranges, {:.2} M ranges/s)",
        merged.len(),
        if merge_secs > 0.0 {
            input_ranges as f64 / merge_secs / 1_000_000.0
        } else {
            0.0
        }
    );

    let started = Instant::now();
    let hash = merged.content_hash();
    black_box(hash);
    println!(
        "  content_hash: {:.1} ms (hash {hash:016x})",
        started.elapsed().as_secs_f64() * 1000.0
    );

    let started = Instant::now();
    let mut sink = CountingSink::default();
    merged.write_p2p(&mut sink).expect("write to counting sink");
    let export_ms = started.elapsed().as_secs_f64() * 1000.0;
    println!(
        "  canonical write_p2p ({} lines, {:.1} MiB): {export_ms:.1} ms",
        sink.lines,
        sink.bytes as f64 / 1_048_576.0
    );
}

#[derive(Default)]
struct CountingSink {
    bytes: usize,
    lines: usize,
}

impl io::Write for CountingSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes = self.bytes.saturating_add(buf.len());
        self.lines = self
            .lines
            .saturating_add(buf.iter().filter(|&&byte| byte == b'\n').count());
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn build_sets(v4_count: usize, v6_count: usize) -> Vec<IpRangeSet> {
    let mut sets: Vec<IpRangeSet> = (0..SETS).map(|_| IpRangeSet::default()).collect();
    let base_v4 = v4_count / SETS;
    let extra_v4 = v4_count % SETS;
    for (set_index, set) in sets.iter_mut().enumerate() {
        let count = base_v4 + usize::from(set_index < extra_v4);
        set.v4.reserve(count);
        for j in 0..count {
            // Every fifth global range overlaps its neighbor, while each
            // individual set stays sorted with gaps (the normalized input
            // shape the k-way merge expects). This keeps the merged output
            // large enough to measure hashing and canonical export too.
            let global_index = set_index + j * SETS;
            let start = 1_000u64 + global_index as u64 * 4_000;
            let length = if global_index % 5 == 0 { 5_500 } else { 2_200 };
            let end = start + length + (global_index as u64 % 200);
            set.v4.push((start as u32, end as u32));
        }
    }

    let base_v6 = v6_count / SETS;
    let extra_v6 = v6_count % SETS;
    for (set_index, set) in sets.iter_mut().enumerate() {
        let count = base_v6 + usize::from(set_index < extra_v6);
        set.v6.reserve(count);
        for j in 0..count {
            let global_index = set_index + j * SETS;
            let start = 0x2001_0db8_0000_0000u128 + global_index as u128 * 1_000_000;
            let end = start + ((global_index as u128 % 5 == 0) as u128) * 700_000 + 300_000;
            set.v6.push((start, end));
        }
    }
    sets
}
