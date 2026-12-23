//! Opt-in micro-benchmark for the `special_characters_filter` text kernel.
//!
//! Run with:
//!
//! ```bash
//! cargo test --release --offline --manifest-path rust/kernels/Cargo.toml \
//!   -p mmops-kernel-text --lib kernel_bench -- --ignored --nocapture
//! ```
//!
//! `MMOPS_BENCH_ROUNDS` overrides the default 7 interleaved timed rounds. The
//! workloads, generators, and reference-style kernel mirror the benchmark
//! protocol used on Kunpeng 920B so 950 / x86 runs stay comparable.

use std::hint::black_box;
use std::time::Instant;

#[cfg(target_arch = "aarch64")]
use crate::count_specials_and_chars;
use crate::special_characters::count_specials_and_chars_scalar;
#[cfg(target_arch = "aarch64")]
use crate::special_characters::is_ascii_special_byte;

fn next_lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state
}

fn gen_reference_workload(n: usize) -> Vec<String> {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let ascii_only = next_lcg(&mut state) % 10 < 7;
        let len = 80 + (next_lcg(&mut state) % 320) as usize;
        let mut s = String::with_capacity(len * 2);
        for _ in 0..len {
            let r = next_lcg(&mut state) % 100;
            if ascii_only {
                s.push(match r {
                    0..=59 => (b'a' + (next_lcg(&mut state) % 26) as u8) as char,
                    60..=79 => (b'0' + (next_lcg(&mut state) % 10) as u8) as char,
                    _ => [' ', '.', ',', '!', '?', '-', '\'', '"']
                        [(next_lcg(&mut state) % 8) as usize],
                });
            } else {
                s.push(match r {
                    0..=59 => (b'a' + (next_lcg(&mut state) % 26) as u8) as char,
                    60..=75 => (b'0' + (next_lcg(&mut state) % 10) as u8) as char,
                    76..=89 => {
                        char::from_u32(0x4e00 + (next_lcg(&mut state) % 20000) as u32).unwrap()
                    }
                    90..=96 => {
                        [' ', '.', ',', '!', '?', '-', '\''][(next_lcg(&mut state) % 7) as usize]
                    }
                    _ => char::from_u32(0x1f300 + (next_lcg(&mut state) % 100) as u32).unwrap(),
                });
            }
        }
        out.push(s);
    }
    out
}

fn gen_workload(kind: &str, n: usize) -> Vec<String> {
    let mut state: u64 = 0x0123_4567_89ab_cdef ^ (kind.len() as u64);
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let mut s = String::new();
        match kind {
            "pure_ascii" => {
                let len = 80 + (next_lcg(&mut state) % 320) as usize;
                for _ in 0..len {
                    let r = next_lcg(&mut state) % 100;
                    s.push(match r {
                        0..=59 => (b'a' + (next_lcg(&mut state) % 26) as u8) as char,
                        60..=79 => (b'0' + (next_lcg(&mut state) % 10) as u8) as char,
                        _ => [' ', '.', ',', '!', '?', '-', '\'', '"']
                            [(next_lcg(&mut state) % 8) as usize],
                    });
                }
            }
            "mixed_cjk" => {
                let len = 60 + (next_lcg(&mut state) % 120) as usize;
                for _ in 0..len {
                    let r = next_lcg(&mut state) % 100;
                    if r < 45 {
                        s.push((b'a' + (next_lcg(&mut state) % 26) as u8) as char);
                    } else if r < 80 {
                        s.push(
                            char::from_u32(0x4e00 + (next_lcg(&mut state) % 20000) as u32).unwrap(),
                        );
                    } else if r < 92 {
                        s.push(
                            [' ', '，', '。', '！', '—', '…'][(next_lcg(&mut state) % 6) as usize],
                        );
                    } else {
                        s.push(
                            char::from_u32(0x1f300 + (next_lcg(&mut state) % 100) as u32).unwrap(),
                        );
                    }
                }
            }
            "emoji_mix" => {
                // ~200 B strings: emoji interspersed with ASCII words, CJK
                // and punctuation, mirroring the reference emoji_mix corpus
                // shape (avg 202 B).
                let target = 170 + (next_lcg(&mut state) % 65) as usize;
                while s.len() < target {
                    let r = next_lcg(&mut state) % 100;
                    if r < 40 {
                        let word_len = 2 + (next_lcg(&mut state) % 6) as usize;
                        for _ in 0..word_len {
                            s.push((b'a' + (next_lcg(&mut state) % 26) as u8) as char);
                        }
                        s.push(' ');
                    } else if r < 58 {
                        s.push(
                            [' ', '.', ',', '!', '?', '-', '\'', '"']
                                [(next_lcg(&mut state) % 8) as usize],
                        );
                    } else if r < 86 {
                        s.push(
                            char::from_u32(0x4e00 + (next_lcg(&mut state) % 20000) as u32).unwrap(),
                        );
                    } else {
                        s.push(
                            char::from_u32(0x1f300 + (next_lcg(&mut state) % 100) as u32).unwrap(),
                        );
                    }
                }
            }
            "emoji_dense" => {
                let emojis = 12 + (next_lcg(&mut state) % 20) as usize;
                for i in 0..emojis {
                    if i % 5 == 4 {
                        s.push('a');
                    }
                    s.push(char::from_u32(0x1f300 + (next_lcg(&mut state) % 100) as u32).unwrap());
                }
            }
            "short" => {
                let chars = 1 + (next_lcg(&mut state) % 15) as usize;
                for _ in 0..chars {
                    let r = next_lcg(&mut state) % 100;
                    if r < 55 {
                        s.push((b'a' + (next_lcg(&mut state) % 26) as u8) as char);
                    } else if r < 75 {
                        s.push([' ', '.', ',', '!', '?'][(next_lcg(&mut state) % 5) as usize]);
                    } else if r < 90 {
                        s.push(
                            char::from_u32(0x4e00 + (next_lcg(&mut state) % 20000) as u32).unwrap(),
                        );
                    } else {
                        s.push(
                            char::from_u32(0x1f300 + (next_lcg(&mut state) % 100) as u32).unwrap(),
                        );
                    }
                }
            }
            "short_ascii" => {
                let chars = 1 + (next_lcg(&mut state) % 15) as usize;
                for _ in 0..chars {
                    let r = next_lcg(&mut state) % 100;
                    if r < 55 {
                        s.push((b'a' + (next_lcg(&mut state) % 26) as u8) as char);
                    } else {
                        s.push([' ', '.', ',', '!', '?'][(next_lcg(&mut state) % 5) as usize]);
                    }
                }
            }
            "long_ascii" => {
                for _ in 0..4096 {
                    let r = next_lcg(&mut state) % 100;
                    s.push(match r {
                        0..=59 => (b'a' + (next_lcg(&mut state) % 26) as u8) as char,
                        60..=79 => (b'0' + (next_lcg(&mut state) % 10) as u8) as char,
                        _ => [' ', '.', ',', '!', '?', '-', '\'', '"']
                            [(next_lcg(&mut state) % 8) as usize],
                    });
                }
            }
            "long_mixed" => {
                for _ in 0..4096 {
                    let r = next_lcg(&mut state) % 100;
                    if r < 45 {
                        s.push((b'a' + (next_lcg(&mut state) % 26) as u8) as char);
                    } else if r < 80 {
                        s.push(
                            char::from_u32(0x4e00 + (next_lcg(&mut state) % 20000) as u32).unwrap(),
                        );
                    } else if r < 92 {
                        s.push(
                            [' ', '，', '。', '！', '—', '…'][(next_lcg(&mut state) % 6) as usize],
                        );
                    } else {
                        s.push(
                            char::from_u32(0x1f300 + (next_lcg(&mut state) % 100) as u32).unwrap(),
                        );
                    }
                }
            }
            _ => unreachable!(),
        }
        out.push(s);
    }
    out
}

// ---- Reference-repository kernel shape (mmops-simd::chars), AArch64 only ----

#[cfg(target_arch = "aarch64")]
mod reference_style {
    use std::arch::aarch64::*;

    use crate::special_characters::{
        count_specials_and_chars_scalar, is_ascii_special_byte, is_non_ascii_special,
    };

    #[target_feature(enable = "neon")]
    unsafe fn ascii_special_mask_neon(v: uint8x16_t) -> uint8x16_t {
        let whitespace = vorrq_u8(
            vandq_u8(vcgeq_u8(v, vdupq_n_u8(0x09)), vcleq_u8(v, vdupq_n_u8(0x0D))),
            vceqq_u8(v, vdupq_n_u8(0x20)),
        );
        let printable = vandq_u8(vcgeq_u8(v, vdupq_n_u8(0x21)), vcleq_u8(v, vdupq_n_u8(0x7E)));
        let upper = vandq_u8(vcgeq_u8(v, vdupq_n_u8(b'A')), vcleq_u8(v, vdupq_n_u8(b'Z')));
        let lower = vandq_u8(vcgeq_u8(v, vdupq_n_u8(b'a')), vcleq_u8(v, vdupq_n_u8(b'z')));
        let punct_digit = vandq_u8(printable, vmvnq_u8(vorrq_u8(upper, lower)));
        vorrq_u8(whitespace, punct_digit)
    }

    #[target_feature(enable = "neon")]
    pub(super) unsafe fn count_ascii_special_neon(bytes: &[u8]) -> usize {
        let n = bytes.len();
        let ptr = bytes.as_ptr();
        let mut i = 0usize;
        let mut count = 0usize;
        unsafe {
            while i + 16 <= n {
                let v = vld1q_u8(ptr.add(i));
                let mask = ascii_special_mask_neon(v);
                count += vaddvq_u8(vandq_u8(mask, vdupq_n_u8(1))) as usize;
                i += 16;
            }
            while i < n {
                if is_ascii_special_byte(*ptr.add(i)) {
                    count += 1;
                }
                i += 1;
            }
        }
        count
    }

    #[inline]
    unsafe fn decode_utf8_at(ptr: *const u8, p: usize) -> (u32, usize) {
        unsafe {
            let b0 = *ptr.add(p);
            if b0 < 0x80 {
                (b0 as u32, 1)
            } else if b0 < 0xE0 {
                let b1 = *ptr.add(p + 1);
                ((((b0 & 0x1F) as u32) << 6) | ((b1 & 0x3F) as u32), 2)
            } else if b0 < 0xF0 {
                let b1 = *ptr.add(p + 1);
                let b2 = *ptr.add(p + 2);
                (
                    (((b0 & 0x0F) as u32) << 12)
                        | (((b1 & 0x3F) as u32) << 6)
                        | ((b2 & 0x3F) as u32),
                    3,
                )
            } else {
                let b1 = *ptr.add(p + 1);
                let b2 = *ptr.add(p + 2);
                let b3 = *ptr.add(p + 3);
                (
                    (((b0 & 0x07) as u32) << 18)
                        | (((b1 & 0x3F) as u32) << 12)
                        | (((b2 & 0x3F) as u32) << 6)
                        | ((b3 & 0x3F) as u32),
                    4,
                )
            }
        }
    }

    #[target_feature(enable = "neon")]
    unsafe fn count_mixed_neon(bytes: &[u8]) -> (usize, usize) {
        let n = bytes.len();
        let ptr = bytes.as_ptr();
        let mut specials = 0usize;
        let mut chars = 0usize;
        let mut i = 0usize;
        unsafe {
            while i + 16 <= n {
                let v = vld1q_u8(ptr.add(i));
                let cont = vceqq_u8(vandq_u8(v, vdupq_n_u8(0xC0)), vdupq_n_u8(0x80));
                let lead = vmvnq_u8(cont);
                chars += vaddvq_u8(vandq_u8(lead, vdupq_n_u8(1))) as usize;

                let special = ascii_special_mask_neon(v);
                specials += vaddvq_u8(vandq_u8(special, vdupq_n_u8(1))) as usize;

                let na_lead = vandq_u8(vcgeq_u8(v, vdupq_n_u8(0x80)), lead);
                let packed = vshrn_n_u16::<4>(vreinterpretq_u16_u8(na_lead));
                let bits = vreinterpret_u64_u8(packed);
                let mut nz = vget_lane_u64(bits, 0) & 0x1111_1111_1111_1111;
                while nz != 0 {
                    let lane = (nz.trailing_zeros() as usize) >> 2;
                    let (cp, _) = decode_utf8_at(ptr, i + lane);
                    if is_non_ascii_special(cp) {
                        specials += 1;
                    }
                    nz &= nz - 1;
                }
                i += 16;
            }
            while i < n {
                let b = *ptr.add(i);
                if b < 0x80 {
                    chars += 1;
                    if is_ascii_special_byte(b) {
                        specials += 1;
                    }
                    i += 1;
                } else if b < 0xC0 {
                    i += 1;
                } else {
                    let (cp, w) = decode_utf8_at(ptr, i);
                    chars += 1;
                    if is_non_ascii_special(cp) {
                        specials += 1;
                    }
                    i += w;
                }
            }
        }
        (specials, chars)
    }

    pub(super) fn count(text: &str) -> (usize, usize) {
        let bytes = text.as_bytes();
        if text.is_ascii() {
            if bytes.is_empty() {
                (0, 0)
            } else {
                (unsafe { count_ascii_special_neon(bytes) }, bytes.len())
            }
        } else if bytes.len() >= 16 {
            unsafe { count_mixed_neon(bytes) }
        } else {
            // Reference falls back to scalar when len < 16 before dispatching.
            count_specials_and_chars_scalar(text)
        }
    }
}

fn median(mut values: Vec<f64>) -> (f64, f64) {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (values[values.len() / 2], values[0])
}

fn run_workload(name: &str, texts: &[String], rounds: usize) {
    let total_bytes: usize = texts.iter().map(|s| s.len()).sum();
    let total_chars: usize = texts.iter().map(|s| s.chars().count()).sum();
    println!(
        "  [{name}] n={} bytes={} (~{:.1} MB) chars={total_chars}",
        texts.len(),
        total_bytes,
        total_bytes as f64 / 1e6
    );

    let methods: Vec<(&str, Box<dyn Fn(&[String]) -> (usize, usize)>)> = {
        #[allow(unused_mut)]
        let mut methods: Vec<(&str, Box<dyn Fn(&[String]) -> (usize, usize)>)> = Vec::new();

        #[cfg(target_arch = "aarch64")]
        {
            methods.push((
                "ours_neon",
                Box::new(|ts: &[String]| {
                    let mut s = 0usize;
                    let mut c = 0usize;
                    for t in ts {
                        let (a, b) = count_specials_and_chars(t);
                        s += a;
                        c += b;
                    }
                    (s, c)
                }),
            ));
        }
        #[cfg(not(target_arch = "aarch64"))]
        {
            methods.push((
                "ours_scalar",
                Box::new(|ts: &[String]| {
                    let mut s = 0usize;
                    let mut c = 0usize;
                    for t in ts {
                        let (a, b) = count_specials_and_chars_scalar(t);
                        s += a;
                        c += b;
                    }
                    (s, c)
                }),
            ));
        }
        #[cfg(target_arch = "aarch64")]
        {
            methods.push((
                "ours_scalar",
                Box::new(|ts: &[String]| {
                    let mut s = 0usize;
                    let mut c = 0usize;
                    for t in ts {
                        let (a, b) = count_specials_and_chars_scalar(t);
                        s += a;
                        c += b;
                    }
                    (s, c)
                }),
            ));
            methods.push((
                "reference_style",
                Box::new(|ts: &[String]| {
                    let mut s = 0usize;
                    let mut c = 0usize;
                    for t in ts {
                        let (a, b) = reference_style::count(t);
                        s += a;
                        c += b;
                    }
                    (s, c)
                }),
            ));
            methods.push((
                "ascii_only_neon",
                Box::new(|ts: &[String]| {
                    let mut total = 0usize;
                    for t in ts {
                        let b = t.as_bytes();
                        total += if b.len() >= 16 {
                            unsafe { reference_style::count_ascii_special_neon(black_box(b)) }
                        } else {
                            b.iter().filter(|&&x| is_ascii_special_byte(x)).count()
                        };
                    }
                    (total, 0)
                }),
            ));
        }
        methods
    };

    let checksums: Vec<(usize, usize)> = methods.iter().map(|(_, f)| f(black_box(texts))).collect();
    let reference_checksum = checksums[0];
    for (idx, (label, _)) in methods.iter().enumerate() {
        if *label == "ascii_only_neon" {
            continue;
        }
        assert_eq!(
            checksums[idx], reference_checksum,
            "{label} vs {} mismatch [{name}]",
            methods[0].0
        );
    }

    let mut times: Vec<Vec<f64>> = methods.iter().map(|_| Vec::with_capacity(rounds)).collect();
    for _ in 0..rounds {
        for (idx, (_, f)) in methods.iter().enumerate() {
            let t0 = Instant::now();
            let got = f(black_box(texts));
            let dt = t0.elapsed().as_secs_f64();
            assert_eq!(got, checksums[idx], "non-deterministic result [{name}]");
            times[idx].push(dt);
        }
    }

    let mut medians: Vec<(&str, f64)> = Vec::with_capacity(methods.len());
    for (idx, (label, _)) in methods.iter().enumerate() {
        let (med, min) = median(times[idx].clone());
        medians.push((label, med));
        let (s, c) = checksums[idx];
        if *label == "ascii_only_neon" {
            println!(
                "    {label:>22}: median={:>8.4}s min={:>8.4}s  {:>7.1} MB/s  checksum={}",
                med,
                min,
                (total_bytes as f64 / 1e6) / med,
                s
            );
        } else {
            println!(
                "    {label:>22}: median={:>8.4}s min={:>8.4}s  {:>7.1} MB/s  checksum=({s},{c})",
                med,
                min,
                (total_bytes as f64 / 1e6) / med,
            );
        }
    }

    #[cfg(target_arch = "aarch64")]
    {
        let lookup = |needle: &str| -> f64 {
            medians
                .iter()
                .find(|(label, _)| *label == needle)
                .map(|(_, t)| *t)
                .expect("method present")
        };
        let ours = lookup("ours_neon");
        let scalar = lookup("ours_scalar");
        let reference = lookup("reference_style");
        let ascii = lookup("ascii_only_neon");
        println!(
            "    speedup: ours_neon/scalar = {:.2}x, ours_neon/reference = {:.2}x, \
             ours_scalar/reference = {:.2}x, ascii_neon/scalar = {:.2}x",
            scalar / ours,
            reference / ours,
            reference / scalar,
            scalar / ascii
        );
    }
}

#[test]
#[ignore = "performance benchmark; run explicitly with --ignored --nocapture"]
fn kernel_bench_microbench() {
    println!("arch={}", std::env::consts::ARCH);
    #[cfg(target_arch = "aarch64")]
    println!("asimd={}", std::arch::is_aarch64_feature_detected!("asimd"));
    #[cfg(target_arch = "x86_64")]
    {
        println!(
            "avx2={} avx512f={} avx512bw={}",
            std::arch::is_x86_feature_detected!("avx2"),
            std::arch::is_x86_feature_detected!("avx512f"),
            std::arch::is_x86_feature_detected!("avx512bw")
        );
    }
    let rounds: usize = std::env::var("MMOPS_BENCH_ROUNDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(7);
    println!("rounds={rounds}");

    let reference = gen_reference_workload(200_000);
    run_workload("reference_gen_70pct_ascii_200k", &reference, rounds);

    let pure_ascii = gen_workload("pure_ascii", 200_000);
    run_workload("pure_ascii_200k", &pure_ascii, rounds);

    let mixed_cjk = gen_workload("mixed_cjk", 100_000);
    run_workload("mixed_cjk_100k", &mixed_cjk, rounds);

    let emoji_mix = gen_workload("emoji_mix", 100_000);
    run_workload("emoji_mix_100k", &emoji_mix, rounds);

    let emoji_dense = gen_workload("emoji_dense", 100_000);
    run_workload("emoji_dense_100k", &emoji_dense, rounds);

    let short = gen_workload("short", 500_000);
    run_workload("short_1_15chars_500k", &short, rounds);

    let short_ascii = gen_workload("short_ascii", 500_000);
    run_workload("short_ascii_1_15chars_500k", &short_ascii, rounds);

    let long_ascii = gen_workload("long_ascii", 20_000);
    run_workload("long_ascii_4k_20k", &long_ascii, rounds);

    let long_mixed = gen_workload("long_mixed", 20_000);
    run_workload("long_mixed_4k_20k", &long_mixed, rounds);
}
