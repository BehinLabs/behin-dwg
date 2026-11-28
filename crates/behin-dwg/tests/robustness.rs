//! Mutated and truncated corpus files must never make the library panic.
//! (The fuzz targets in `fuzz/` go much further; this runs on stable.)
use std::panic;

#[test]
fn mutated_corpus_never_panics() {
    let dir = format!("{}/../../corpus/libredwg", env!("CARGO_MANIFEST_DIR"));
    let mut x = 0x2545F4914F6CDD1Du64;
    let mut rnd = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let mut panics = std::collections::BTreeMap::<String, usize>::new();
    let mut runs = 0;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for f in entries {
        let p = f.unwrap().path();
        let orig = std::fs::read(&p).unwrap();
        for _ in 0..40 {
            let mut d = orig.clone();
            match rnd() % 3 {
                0 => {
                    let n = rnd() as usize % d.len();
                    d.truncate(n);
                }
                1 => {
                    for _ in 0..1 + rnd() % 8 {
                        let i = rnd() as usize % d.len();
                        d[i] = rnd() as u8;
                    }
                }
                _ => {
                    let i = rnd() as usize % d.len();
                    let n = (rnd() as usize % 64).min(d.len() - i);
                    for b in &mut d[i..i + n] {
                        *b = rnd() as u8;
                    }
                }
            }
            runs += 1;
            let r = panic::catch_unwind(|| {
                if let Ok(dr) = behin_dwg::Drawing::from_bytes(&d) {
                    let _ = dr.to_bytes();
                    let _ = dr.preview();
                    let _ = dr.data_storage();
                }
            });
            if let Err(e) = r {
                let msg = e
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                *panics
                    .entry(msg.lines().next().unwrap_or("").chars().take(120).collect())
                    .or_default() += 1;
            }
        }
    }
    eprintln!("{runs} runs");
    assert!(panics.is_empty(), "panics (count, message): {panics:#?}");
}
