//! Spike B1 stress run on the real clipboard. Ignored by default because it replaces the clipboard 1,200 times.
//!
//! NOTE: Run it only with sync paused and the clipboard saved, for example `cargo test -p copyclip-platform --test clipboard_stress -- --ignored --nocapture`.
//! NOTE: Another process should hold the clipboard open in a loop meanwhile, so the open and NULL-handle retries are exercised.

#![cfg(windows)]

use copyclip_platform::clipboard;

#[test]
#[ignore = "replaces the real clipboard 1,200 times"]
fn write_then_read_1200_cycles() {
    let cycles: u32 = std::env::var("COPYCLIP_STRESS_CYCLES").ok().and_then(|v| v.parse().ok()).unwrap_or(1200);
    let (mut missing, mut wrong, mut write_errors, mut read_errors) = (0u32, 0u32, 0u32, 0u32);
    let started = std::time::Instant::now();
    for i in 0..cycles {
        let text = format!("copyclip-stress-{i}");
        if let Err(e) = clipboard::write_text_sensitive(&text) {
            write_errors += 1;
            eprintln!("cycle {i}: write failed: {e}");
            continue;
        }
        match clipboard::read_text() {
            Ok(Some(got)) if got == text => {}
            Ok(Some(_)) => wrong += 1,
            Ok(None) => {
                missing += 1;
                eprintln!("cycle {i}: NULL handle after retries");
            }
            Err(e) => {
                read_errors += 1;
                eprintln!("cycle {i}: read failed: {e}");
            }
        }
    }
    println!(
        "cycles={cycles} missing={missing} wrong={wrong} write_errors={write_errors} read_errors={read_errors} elapsed_ms={}",
        started.elapsed().as_millis()
    );
    assert_eq!((missing, write_errors, read_errors), (0, 0, 0));
}
