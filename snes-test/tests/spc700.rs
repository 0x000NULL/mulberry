//! SingleStepTests SPC700 (github.com/SingleStepTests/spc700, v1): every opcode, checked for
//! registers and memory (the M5 gate) and, as a metric, for the exact bus-cycle sequence.
//!
//! The suite has 1000 tests per opcode; by default the first 200 of each file run,
//! `SNES_SST_FULL=1` runs them all:
//! `cargo test --release -p snes-test --test spc700`.

use serde::Deserialize;
use snes_core::apu::smp::{Smp, SmpBus};
use std::path::Path;

#[derive(Deserialize)]
struct Test {
    name: String,
    initial: State,
    #[serde(rename = "final")]
    fin: State,
    cycles: Vec<(Option<u16>, Option<u8>, String)>,
}

#[derive(Deserialize)]
struct State {
    pc: u16,
    a: u8,
    x: u8,
    y: u8,
    sp: u8,
    psw: u8,
    ram: Vec<(u16, u8)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cycle {
    /// A read; the suite leaves the value out (`None`) for dummy reads.
    Read(u16, Option<u8>),
    Write(u16, u8),
    Wait,
}

struct TestBus {
    mem: Vec<u8>,
    cycles: Vec<Cycle>,
}

impl SmpBus for TestBus {
    fn read(&mut self, addr: u16) -> u8 {
        let v = self.mem[addr as usize];
        self.cycles.push(Cycle::Read(addr, Some(v)));
        v
    }
    fn write(&mut self, addr: u16, value: u8) {
        self.mem[addr as usize] = value;
        self.cycles.push(Cycle::Write(addr, value));
    }
    fn idle(&mut self) {
        self.cycles.push(Cycle::Wait);
    }
}

#[derive(Default)]
struct FileResult {
    ran: usize,
    state_fail: usize,
    cycle_fail: usize,
    first_failure: Option<String>,
    first_cycle_failure: Option<String>,
}

fn run_file(path: &Path, limit: usize) -> FileResult {
    let text = std::fs::read_to_string(path).unwrap();
    let tests: Vec<Test> = serde_json::from_str(&text).unwrap();
    let mut r = FileResult::default();
    for t in tests.iter().take(limit) {
        r.ran += 1;
        let mut bus = TestBus { mem: vec![0; 0x10000], cycles: Vec::new() };
        for &(a, v) in &t.initial.ram {
            bus.mem[a as usize] = v;
        }
        let i = &t.initial;
        let mut smp = Smp::new();
        smp.a = i.a;
        smp.x = i.x;
        smp.y = i.y;
        smp.sp = i.sp;
        smp.pc = i.pc;
        smp.psw = i.psw;
        smp.step(&mut bus);
        // SLEEP / STOP: the suite keeps recording the halted core's cycles.
        while smp.halted && bus.cycles.len() < t.cycles.len() {
            smp.step(&mut bus);
        }
        bus.cycles.truncate(t.cycles.len());

        let f = &t.fin;
        let mut diffs = Vec::new();
        for (name, got, want) in [
            ("pc", smp.pc, f.pc),
            ("a", smp.a as u16, f.a as u16),
            ("x", smp.x as u16, f.x as u16),
            ("y", smp.y as u16, f.y as u16),
            ("sp", smp.sp as u16, f.sp as u16),
            ("psw", smp.psw as u16, f.psw as u16),
        ] {
            if got != want {
                diffs.push(format!("{name}={got:X} want {want:X}"));
            }
        }
        for &(addr, want) in &f.ram {
            let got = bus.mem[addr as usize];
            if got != want {
                diffs.push(format!("[{addr:04X}]={got:02X} want {want:02X}"));
            }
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
            .map(|(a, v, k)| match k.as_str() {
                "write" => Cycle::Write(a.unwrap_or(0), v.unwrap_or(0)),
                "read" => Cycle::Read(a.unwrap_or(0), *v),
                _ => Cycle::Wait,
            })
            .collect();
        // A dummy read's value is unspecified: compare its address only.
        let got: Vec<Cycle> = bus
            .cycles
            .iter()
            .zip(want.iter().map(Some).chain(std::iter::repeat(None)))
            .map(|(g, w)| match (g, w) {
                (Cycle::Read(a, _), Some(Cycle::Read(_, None))) => Cycle::Read(*a, None),
                _ => *g,
            })
            .collect();
        if got != want {
            r.cycle_fail += 1;
            if r.first_cycle_failure.is_none() {
                r.first_cycle_failure = Some(format!("{}: got {got:?} want {want:?}", t.name));
            }
        }
    }
    r
}

#[test]
fn singlestep_spc700() {
    let Some(dir) = snes_test::tests_dir() else {
        eprintln!("SNES_TESTS_DIR unset: skipping");
        return;
    };
    let dir = dir.join("spc700").join("v1");
    if !dir.is_dir() {
        if std::env::var("SNES_TESTS_REQUIRED").as_deref() == Ok("1") {
            panic!("{} missing", dir.display());
        }
        eprintln!("{} missing: skipping (scripts/fetch-tests.ps1 -SingleStep)", dir.display());
        return;
    }
    let full = std::env::var("SNES_SST_FULL").as_deref() == Ok("1");
    let limit = if full { usize::MAX } else { 200 };
    let only = std::env::var("SNES_SST_ONLY").ok();

    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter(|p| {
            only.as_ref().is_none_or(|o| {
                p.file_stem().unwrap().to_string_lossy().eq_ignore_ascii_case(o.as_str())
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

    let (mut ran, mut state_fail, mut cycle_fail) = (0, 0, 0);
    let mut failing = Vec::new();
    let mut cycle_failing = Vec::new();
    for (name, r) in &results {
        ran += r.ran;
        state_fail += r.state_fail;
        cycle_fail += r.cycle_fail;
        if r.state_fail > 0 {
            failing.push(format!("  {name}: {}/{} - {}", r.state_fail, r.ran, r.first_failure.as_deref().unwrap_or("")));
        }
        if r.cycle_fail > 0 {
            cycle_failing.push(format!("  {name}({}) {}", r.cycle_fail, r.first_cycle_failure.as_deref().unwrap_or("")));
        }
    }
    println!(
        "SPC700 SST: {} files, {ran} tests; registers+memory {:.3}% ({state_fail} fail); bus cycles {:.3}% ({cycle_fail} fail)",
        results.len(),
        100.0 * (ran - state_fail) as f64 / ran as f64,
        100.0 * (ran - cycle_fail) as f64 / ran as f64,
    );
    if !cycle_failing.is_empty() {
        println!("bus-cycle mismatches:\n{}", cycle_failing.join("\n"));
    }
    assert!(failing.is_empty(), "register/memory failures:\n{}", failing.join("\n"));
}
