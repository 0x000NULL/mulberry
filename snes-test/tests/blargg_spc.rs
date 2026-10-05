//! blargg's SPC test ROMs (snes-test-roms/blargg-spc-6): spc_smp, spc_timer,
//! spc_mem_access_times and spc_dsp6.
//!
//! Each ROM is a menu of test banks. A bank is 4 KiB of SPC700 code with its own shell: the
//! ROM's 65816 side uploads it through the IPL to $0400, starts it at $0430, prints what the
//! shell sends over the ports, and reads the verdict from port 3 when the shell jumps back to
//! the boot ROM (1 = passed, else the number of the failing check).
//!
//! These tests play the 65816's part directly against [`Apu`]: upload a bank, serve the
//! shell's print commands, collect the verdict. That runs every bank, not just up to the
//! first failure, and reports each sub-test.
//!
//! `BLARGG_SPC_VERBOSE=1` prints every bank's result and output text.

use snes_core::apu::Apu;
use std::path::PathBuf;

const BANK: usize = 0x1000;
const LOAD: u16 = 0x0400;
const ENTRY: u16 = 0x0430;

struct BankResult {
    name: String,
    /// Port 3 at the end: 1 = passed, else the failing check's number.
    code: u8,
    /// What the shell printed.
    text: String,
}

fn rom_dir() -> Option<PathBuf> {
    let d = snes_test::tests_dir()?.join("snes-test-roms").join("blargg-spc-6");
    if d.is_dir() {
        Some(d)
    } else {
        if std::env::var("SNES_TESTS_REQUIRED").as_deref() == Ok("1") {
            panic!("{} missing", d.display());
        }
        eprintln!("{} missing: skipping", d.display());
        None
    }
}

/// Runs the APU in small steps until `port` reads `value`, or `None` after `limit` cycles.
fn wait_port(apu: &mut Apu, port: usize, value: u8, limit: u64) -> Option<()> {
    let end = apu.cycles() + limit;
    while apu.cpu_read(port) != value {
        if apu.cycles() >= end {
            return None;
        }
        apu.run_until(apu.cycles() + 2);
    }
    Some(())
}

/// The documented IPL upload: one block at `addr`, then execute `entry`.
fn upload(apu: &mut Apu, addr: u16, data: &[u8], entry: u16) {
    wait_port(apu, 0, 0xAA, 100_000).expect("IPL ready");
    wait_port(apu, 1, 0xBB, 100_000).expect("IPL ready");
    apu.cpu_write(2, addr as u8);
    apu.cpu_write(3, (addr >> 8) as u8);
    apu.cpu_write(1, 1);
    apu.cpu_write(0, 0xCC);
    wait_port(apu, 0, 0xCC, 10_000).expect("kick echoed");
    for (i, &b) in data.iter().enumerate() {
        apu.cpu_write(1, b);
        apu.cpu_write(0, i as u8);
        wait_port(apu, 0, i as u8, 10_000).expect("byte echoed");
    }
    let kick = ((data.len() + 2) as u8) | 1;
    apu.cpu_write(2, entry as u8);
    apu.cpu_write(3, (entry >> 8) as u8);
    apu.cpu_write(1, 0);
    apu.cpu_write(0, kick);
    wait_port(apu, 0, kick, 10_000).expect("entry kick echoed");
}

/// Uploads and runs one bank; `None` if it never finishes within `limit` SMP cycles.
fn run_bank(bank: &[u8], limit: u64) -> Option<(u8, String)> {
    let mut apu = Apu::new();
    upload(&mut apu, LOAD, bank, ENTRY);
    apu.cpu_write(0, 0);
    let end = apu.cycles() + limit;
    let mut text = String::new();
    // The shell first reports ready with $1234 on ports 0-1; the 65816 acknowledges with 0.
    let mut acked = false;
    // Wait for the IPL to jump to the bank.
    while apu.smp().pc >= 0xFFC0 {
        apu.run_until(apu.cycles() + 2);
    }
    loop {
        apu.run_until(apu.cycles() + 4);
        // Done when the shell is back in the boot ROM and it has signalled ready again (a
        // test may itself run code at $FFC0+, as "wrap-around pc" does).
        if apu.smp().pc >= 0xFFC0 && apu.cpu_read(0) == 0xAA && apu.cpu_read(1) == 0xBB {
            return Some((apu.cpu_read(3), text));
        }
        if apu.cycles() >= end {
            return None;
        }
        let cmd = apu.cpu_read(0);
        if !acked {
            if cmd != 0 {
                // A command: serve it.
                let data = apu.cpu_read(1);
                match cmd {
                    0x43 => text.push(data as char),
                    0x48 | 0x42 => text.push_str(&format!("{data:02X}")),
                    0x57 => text.push_str(&format!("{:02X}{data:02X}", apu.cpu_read(2))),
                    0x52 => apu.cpu_write(1, 0), // a byte requested from the 65816
                    _ => continue,               // the $1234 ready signal and others
                }
                apu.cpu_write(0, 1);
                acked = true;
            }
        } else if cmd == 0 {
            apu.cpu_write(0, 0);
            acked = false;
        }
    }
}

fn run_rom(file: &str) -> Option<Vec<BankResult>> {
    let dir = rom_dir()?;
    let rom = std::fs::read(dir.join(file)).unwrap();
    let verbose = std::env::var("BLARGG_SPC_VERBOSE").as_deref() == Ok("1");
    let only = std::env::var("BLARGG_SPC_ONLY").ok();
    let mut out = Vec::new();
    for off in (0x8000..rom.len() + 1 - BANK).step_by(BANK) {
        let bank = &rom[off..off + BANK];
        if bank[0] != b' ' {
            continue;
        }
        let name = String::from_utf8_lossy(&bank[1..bank[1..].iter().position(|&b| b == 0).unwrap() + 1])
            .into_owned();
        if only.as_ref().is_some_and(|o| !name.contains(o.as_str())) {
            continue;
        }
        let (code, text) = run_bank(bank, 400_000_000).unwrap_or((0xFF, "(timed out)".into()));
        if verbose {
            println!("{file} {name}: {} {}", if code == 1 { "passed" } else { "FAILED" }, text.trim());
        }
        out.push(BankResult { name, code, text });
    }
    Some(out)
}

/// Asserts every bank passes except those listed, each with its documented reason.
fn check(file: &str, allowed: &[(&str, &str)]) {
    let Some(results) = run_rom(file) else { return };
    assert!(!results.is_empty(), "{file}: no test banks found");
    let mut failures = Vec::new();
    let mut passed = 0;
    for r in &results {
        let allowed_fail = allowed.iter().any(|(n, _)| *n == r.name);
        match (r.code == 1, allowed_fail) {
            (true, false) => passed += 1,
            (false, true) => {}
            (true, true) => failures.push(format!("{}: passes now; remove it from the allowed list", r.name)),
            (false, false) => failures.push(format!("{}: failed {:02X} {}", r.name, r.code, r.text.trim())),
        }
    }
    println!("{file}: {passed}/{} banks pass", results.len());
    assert!(failures.is_empty(), "{file}:\n{}", failures.join("\n"));
}

#[test]
fn spc_timer() {
    check("spc_timer.sfc", &[]);
}

#[test]
fn spc_mem_access_times() {
    check("spc_mem_access_times.sfc", &[]);
}

#[test]
fn spc_smp() {
    check(
        "spc_smp.sfc",
        // A CRC of Nintendo's boot ROM. Mulberry's IPL is a clean-room program that speaks
        // the same protocol but is not that code, by design (no firmware dumps).
        &[("CPU/verify IPL ROM", "clean-room IPL is not byte-identical by design")],
    );
}

#[test]
fn spc_dsp6() {
    check("spc_dsp6.sfc", &[]);
}

// ---- The same ROMs through the whole console --------------------------------------------
//
// The bank tests above judge the APU alone. These run each ROM on the full machine (its
// 65816 shell uploads the banks over the real ports) and pin the final screen, which was
// reviewed to read "PASSED TESTS".

fn full_system(file: &str, frames: u32, want: u64) {
    let Some(dir) = rom_dir() else { return };
    let snes = snes_test::run_rom(&dir.join(file), frames).unwrap();
    let got = snes_test::frame_hash(&snes);
    assert_eq!(got, want, "{file}: frame hash {got:016x} after {frames} frames (review with snes-test --png)");
}

#[test]
fn spc_timer_full_system() {
    full_system("spc_timer.sfc", 600, 0x0b2f32654504b8d9);
}

#[test]
fn spc_mem_access_times_full_system() {
    full_system("spc_mem_access_times.sfc", 600, 0x5be76b1ee5ebb94f);
}

/// About 40 s in release: `cargo test --release -p snes-test --test blargg_spc -- --ignored`.
#[test]
#[ignore]
fn spc_dsp6_full_system() {
    full_system("spc_dsp6.sfc", 12000, 0x1464d12c9c9bd832);
}
