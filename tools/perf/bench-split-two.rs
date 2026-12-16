// Standalone extraction-only microbenchmark. Run the exact candidate helper
// using rustc --edition 2024 -O; initialization and drop are outside timing.
use std::{hint::black_box, ops::Range, time::Instant};

#[path = "two-run-rotate.rs"]
mod player_split_extract;

use player_split_extract::{extract_two_ordered, use_extract_two};

fn baseline_two<T>(values: &mut Vec<T>, first: Range<usize>, second: Range<usize>) -> Vec<T> {
    let extracted = first.len();
    let mut moved = Vec::with_capacity(extracted + second.len());
    moved.extend(values.drain(first));
    moved.extend(values.drain(second.start - extracted..second.end - extracted));
    moved
}

struct Payload<const WIDTH: usize> {
    id: usize,
    bytes: [u8; WIDTH],
}

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    len: usize,
    first: (usize, usize),
    second: (usize, usize),
}

fn measure<const WIDTH: usize>(case: Case, candidate: bool) -> f64 {
    let iterations = (48 * 1024 * 1024 / ((WIDTH + 8) * case.len)).clamp(24, 2000);
    let mut inputs: Vec<_> = (0..iterations)
        .map(|outer| {
            (0..case.len)
                .map(|id| Payload {
                    id,
                    bytes: [(id ^ outer) as u8; WIDTH],
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let mut moved = Vec::with_capacity(iterations);
    let start = Instant::now();
    for input in black_box(&mut inputs) {
        let first = black_box(case.first.0..case.first.1);
        let second = black_box(case.second.0..case.second.1);
        moved.push(if candidate {
            extract_two_ordered(input, first, second)
        } else {
            baseline_two(input, first, second)
        });
    }
    let elapsed = start.elapsed().as_secs_f64();
    let signature: usize = inputs
        .iter()
        .zip(&moved)
        .map(|(kept, moved)| {
            kept[0].id ^ moved[0].id ^ kept[0].bytes[0] as usize ^ moved[0].bytes[0] as usize
        })
        .sum();
    black_box((&inputs, &moved, signature));
    elapsed * 1.0e6 / iterations as f64
}

fn report<const WIDTH: usize>(case: Case) {
    for candidate in [false, true] {
        black_box(measure::<WIDTH>(case, candidate));
    }
    let mut old = [0.0; 7];
    let mut new = [0.0; 7];
    for i in 0..old.len() {
        if i % 2 == 0 {
            old[i] = measure::<WIDTH>(case, false);
            new[i] = measure::<WIDTH>(case, true);
        } else {
            new[i] = measure::<WIDTH>(case, true);
            old[i] = measure::<WIDTH>(case, false);
        }
    }
    old.sort_by(f64::total_cmp);
    new.sort_by(f64::total_cmp);
    let guard = use_extract_two::<Payload<WIDTH>>(
        case.len,
        &(case.first.0..case.first.1),
        &(case.second.0..case.second.1),
    );
    println!(
        "{:<22} n={:<4} bytes={:<4} guard={:<5} old={:>8.3} us new={:>8.3} us ratio={:.3}",
        case.name,
        case.len,
        std::mem::size_of::<Payload<WIDTH>>(),
        guard,
        old[3],
        new[3],
        new[3] / old[3]
    );
}

fn main() {
    println!("Median of 7 alternating pairs; extraction only, no predicate scan / initialization / drop.");
    for case in [
        Case {
            name: "short-gap-long-tail",
            len: 500,
            first: (0, 1),
            second: (2, 3),
        },
        Case {
            name: "guard-boundary",
            len: 200,
            first: (0, 2),
            second: (6, 8),
        },
        Case {
            name: "guard-boundary-late",
            len: 500,
            first: (299, 301),
            second: (305, 307),
        },
        Case {
            name: "threshold-boundary",
            len: 144,
            first: (0, 2),
            second: (14, 16),
        },
        Case {
            name: "threshold-dense-span",
            len: 144,
            first: (0, 7),
            second: (8, 16),
        },
        Case {
            name: "short-gap-dense",
            len: 500,
            first: (0, 199),
            second: (200, 438),
        },
        Case {
            name: "short-gap-tail-end",
            len: 500,
            first: (0, 249),
            second: (250, 500),
        },
        Case {
            name: "append-group",
            len: 500,
            first: (0, 1),
            second: (438, 500),
        },
        Case {
            name: "internal-append-group",
            len: 500,
            first: (123, 124),
            second: (438, 500),
        },
        Case {
            name: "two-short-wide-gap",
            len: 500,
            first: (70, 71),
            second: (310, 311),
        },
        Case {
            name: "two-short-wide-gap",
            len: 1024,
            first: (0, 2),
            second: (800, 802),
        },
        Case {
            name: "one-kept-between",
            len: 32,
            first: (2, 3),
            second: (4, 6),
        },
    ] {
        report::<64>(case);
        report::<512>(case);
        report::<2048>(case);
    }
}
