//! SingleStepTests 65816 (github.com/SingleStepTests/65816, v1): every opcode in native and
//! emulation mode, checked for registers and memory (the M1 gate) and, as a metric, for the
//! exact bus-cycle sequence.
//!
//! By default the first 1000 tests of each file run; `SNES_SST_FULL=1` runs all 10,000.
//! Run the full set in release: `cargo test --release -p snes-test --test singlestep`.

use serde::Deserialize;
use snes_core::cpu::{Cpu, CpuBus, RunState};
use std::collections::HashMap;
use std::path::Path;

#[derive(Deserialize)]
struct Test {
    name: String,
    initial: State,
    #[serde(rename = "final")]
    fin: State,
    cycles: Vec<(Option<u32>, Option<u8>, String)>,
}

#[derive(Deserialize)]
struct State {
    pc: u16,
    s: u16,
    p: u8,
    a: u16,
    x: u16,
    y: u16,
    dbr: u8,
    d: u16,
    pbr: u8,
    e: u8,
    ram: Vec<(u32, u8)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cycle {
    Read(u32, u8),
    Write(u32, u8),
    Idle,
}

struct TestBus {
    mem: HashMap<u32, u8>,
    cycles: Vec<Cycle>,
}

impl CpuBus for TestBus {
    fn read(&mut self, addr: u32) -> u8 {
        let v = *self.mem.get(&addr).unwrap_or(&0);
        self.cycles.push(Cycle::Read(addr, v));
        v
    }
    fn write(&mut self, addr: u32, value: u8) {
        self.mem.insert(addr, value);
        self.cycles.push(Cycle::Write(addr, value));
    }
    fn idle(&mut self) {
        self.cycles.push(Cycle::Idle);
    }
}

/// SingleStepTests cases that contradict hardware, as verified by gilyon's cputest (which
/// passes on a real SNES; see its README "undocumented behavior"):
/// - emulation-mode (dp,X): the pointer's high byte is read from (low address + 1) wrapped
///   inside the low address's page; the suite reads it linearly (cputest 0024, 0027);
/// - emulation-mode JSR (a,x) with S = $0100: the pushes run linearly ($0100, $00FF) and SH is
///   forced back afterwards; the suite wraps them inside page 1 (cputest 0277).
fn sst_erratum(t: &Test) -> bool {
    let i = &t.initial;
    if i.e == 0 {
        return false;
    }
    let op = t.name.get(..2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0);
    let operand = |k: u16| {
        let a = (i.pbr as u32) << 16 | i.pc.wrapping_add(k) as u32;
        i.ram.iter().find(|r| r.0 == a).map(|r| r.1).unwrap_or(0)
    };
    match op {
        0x01 | 0x21 | 0x41 | 0x61 | 0x81 | 0xA1 | 0xC1 | 0xE1 => {
            let off = operand(1) as u16;
            let x = i.x & 0xFF;
            let lo = if i.d & 0xFF == 0 { i.d | (off + x) & 0xFF } else { i.d.wrapping_add(off).wrapping_add(x) };
            lo & 0xFF == 0xFF
        }
        0xFC => i.s & 0xFF == 0,
        _ => false,
    }
}

#[derive(Default)]
struct FileResult {
    ran: usize,
    errata: usize,
    state_fail: usize,
    cycle_fail: usize,
    first_failure: Option<String>,
}

fn run_file(path: &Path, limit: usize) -> FileResult {
    let text = std::fs::read_to_string(path).unwrap();
    let tests: Vec<Test> = serde_json::from_str(&text).unwrap();
    let mut r = FileResult::default();
    for t in tests.iter().take(limit) {
        r.ran += 1;
        let mut bus = TestBus { mem: t.initial.ram.iter().copied().collect(), cycles: Vec::new() };
        let i = &t.initial;
        let mut cpu = Cpu::new();
        cpu.a = i.a;
        cpu.x = i.x;
        cpu.y = i.y;
        cpu.s = i.s;
        cpu.d = i.d;
        cpu.dbr = i.dbr;
        cpu.pbr = i.pbr;
        cpu.pc = i.pc;
        cpu.p = i.p;
        // Hardware forces SH = 1 (and M = X = 1) in emulation mode; the suite's initial states
        // don't always, but its final states do.
        cpu.set_e(i.e != 0);
        cpu.step(&mut bus);
        let want_len = t.cycles.len();
        if matches!(t.name.as_bytes()[..2], [b'4', b'4'] | [b'5', b'4']) {
            // MVN/MVP: the suite runs a fixed cycle budget (100), so a test covers several
            // one-byte iterations and stops partway through the next opcode/operand fetch.
            while bus.cycles.len() + 7 <= want_len && cpu.pc == i.pc {
                cpu.step(&mut bus);
            }
            let rest = want_len - bus.cycles.len();
            for k in 0..rest.min(3) {
                let addr = (cpu.pbr as u32) << 16 | cpu.pc.wrapping_add(k as u16) as u32;
                let v = *bus.mem.get(&addr).unwrap_or(&0);
                bus.cycles.push(Cycle::Read(addr, v));
            }
            cpu.pc = cpu.pc.wrapping_add(rest.min(3) as u16);
        }
        if cpu.state != RunState::Running {
            // WAI/STP: the suite records one cycle of the halted bus.
            bus.cycles.push(Cycle::Idle);
        }

        let f = &t.fin;
        let mut diffs = Vec::new();
        let regs = [
            ("pc", cpu.pc as u32, f.pc as u32),
            ("s", cpu.s as u32, f.s as u32),
            ("p", cpu.p as u32, f.p as u32),
            ("a", cpu.a as u32, f.a as u32),
            ("x", cpu.x as u32, f.x as u32),
            ("y", cpu.y as u32, f.y as u32),
            ("dbr", cpu.dbr as u32, f.dbr as u32),
            ("d", cpu.d as u32, f.d as u32),
            ("pbr", cpu.pbr as u32, f.pbr as u32),
            ("e", cpu.e as u32, f.e as u32),
        ];
        for (name, got, want) in regs {
            if got != want {
                diffs.push(format!("{name}={got:X} want {want:X}"));
            }
        }
        for &(addr, want) in &f.ram {
            let got = *bus.mem.get(&addr).unwrap_or(&0);
            if got != want {
                diffs.push(format!("[{addr:06X}]={got:02X} want {want:02X}"));
            }
        }
        if sst_erratum(t) {
            r.errata += 1;
            continue;
        }
        if !diffs.is_empty() {
            r.state_fail += 1;
            if r.first_failure.is_none() {
                r.first_failure = Some(format!("{}: {}", t.name, diffs.join(", ")));
            }
        }

        let want: Vec<Cycle> = t
            .cycles
            .iter()
            .map(|(a, v, f)| match (v, f.as_bytes().get(3)) {
                (Some(v), Some(b'w')) => Cycle::Write(a.unwrap_or(0), *v),
                (Some(v), _) => Cycle::Read(a.unwrap_or(0), *v),
                (None, _) => Cycle::Idle,
            })
            .collect();
        if want != bus.cycles {
            r.cycle_fail += 1;
        }
    }
    r
}

#[test]
fn singlestep_65816() {
    let Some(dir) = snes_test::tests_dir() else {
        eprintln!("SNES_TESTS_DIR unset: skipping");
        return;
    };
    let dir = dir.join("65816").join("v1");
    if !dir.is_dir() {
        // The 3.2 GB 65816 set is local-only (CI doesn't fetch it, like Crabapple's 65x02), so
        // its absence is a skip even with SNES_TESTS_REQUIRED=1.
        eprintln!("{} missing: skipping (local-only; scripts/fetch-tests.ps1 -SingleStep)", dir.display());
        return;
    }
    let full = std::env::var("SNES_SST_FULL").as_deref() == Ok("1");
    let limit = if full { usize::MAX } else { 1000 };
    let only = std::env::var("SNES_SST_ONLY").ok();

    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter(|p| {
            only.as_ref().is_none_or(|o| {
                p.file_stem().unwrap().to_string_lossy().starts_with(o.as_str())
            })
        })
        .collect();
    files.sort();

    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let chunks: Vec<_> = files.chunks(files.len().div_ceil(threads).max(1)).collect();
    let results: Vec<(String, FileResult)> = std::thread::scope(|s| {
        let handles: Vec<_> = chunks
            .iter()
            .map(|chunk| {
                s.spawn(move || {
                    chunk
                        .iter()
                        .map(|p| (p.file_stem().unwrap().to_string_lossy().into_owned(), run_file(p, limit)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });

    let (mut ran, mut state_fail, mut cycle_fail, mut errata) = (0, 0, 0, 0);
    let mut failing = Vec::new();
    let mut cycle_failing = Vec::new();
    for (name, r) in &results {
        ran += r.ran;
        errata += r.errata;
        state_fail += r.state_fail;
        cycle_fail += r.cycle_fail;
        if r.state_fail > 0 {
            failing.push(format!("  {name}: {}/{} - {}", r.state_fail, r.ran, r.first_failure.as_deref().unwrap_or("")));
        }
        if r.cycle_fail > 0 {
            cycle_failing.push(format!("{name}({})", r.cycle_fail));
        }
    }
    let checked = ran - errata;
    println!(
        "65816 SST: {} files, {ran} tests ({errata} documented errata vs hardware excluded); registers+memory {:.3}% ({state_fail} fail); bus cycles {:.3}% ({cycle_fail} fail)",
        results.len(),
        100.0 * (checked - state_fail) as f64 / checked as f64,
        100.0 * (checked - cycle_fail) as f64 / checked as f64,
    );
    if !cycle_failing.is_empty() {
        println!("bus-cycle mismatches: {}", cycle_failing.join(" "));
    }
    assert!(failing.is_empty(), "register/memory failures:\n{}", failing.join("\n"));
}
