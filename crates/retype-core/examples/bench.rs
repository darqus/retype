//! Dependency-free micro-benchmark for the hot paths.
//!
//! Run with: `cargo run --release -p retype-core --example bench`

use std::hint::black_box;
use std::time::Instant;

use retype_core::prelude::*;

fn bench(name: &str, ops: u64, mut f: impl FnMut()) {
    for _ in 0..10_000 {
        f();
    }
    let start = Instant::now();
    for _ in 0..ops {
        f();
    }
    let elapsed = start.elapsed();
    println!(
        "{name:20} {:8.1} ns/op   ({ops} ops in {elapsed:?})",
        elapsed.as_nanos() as f64 / ops as f64
    );
}

fn main() {
    let pair = default_pair();
    let detector = Detector::default_ru_en();
    let en = detector.lang_index("en").unwrap();
    let ru = detector.lang_index("ru").unwrap();
    let converted = pair
        .convert_from("ghbdtn", "en", ConversionMode::Text)
        .unwrap();

    bench("layout convert", 1_000_000, || {
        black_box(pair.convert_from(black_box("ghbdtn"), "en", ConversionMode::Text));
    });

    bench("detect", 1_000_000, || {
        black_box(detector.decide(black_box("ghbdtn"), black_box(&converted), en, ru, true));
    });

    let mut engine = Engine::default_ru_en();
    bench("engine token", 200_000, || {
        for c in "ghbdtn ".chars() {
            let _ = engine.on_char(c);
        }
        engine.set_active_layout("en");
        engine.reset();
    });
}
