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

/// The number of erratum cases in the full suite; a change means the classifier drifted.
const SST_ERRATA_FULL: usize = 308;

/// Checks that an erratum case shows the hardware behaviour (not merely that it differs from
/// the suite), from the recorded bus cycles and the final registers.
fn check_hardware_behaviour(t: &Test, cpu: &Cpu, cycles: &[Cycle]) -> Result<(), String> {
    let i = &t.initial;
    let op = u8::from_str_radix(&t.name[..2], 16).unwrap();
    let reads: Vec<(usize, u32, u8)> = cycles
        .iter()
        .enumerate()
        .filter_map(|(k, c)| match *c {
            Cycle::Read(a, v) => Some((k, a, v)),
            _ => None,
        })
        .collect();
    if op == 0xFC {
        // JSR (a,x) with S = $0100: return address = PC + 2, pushed high then low, linearly.
        let ret = i.pc.wrapping_add(2);
        let writes: Vec<(u32, u8)> =
            cycles.iter().filter_map(|c| if let Cycle::Write(a, v) = *c { Some((a, v)) } else { None }).collect();
        let want = vec![(0x0100, (ret >> 8) as u8), (0x00FF, ret as u8)];
        if writes != want {
            return Err(format!("JSR (a,x) pushes {writes:X?}, want {want:X?}"));
        }
        if cpu.s != 0x01FE {
            return Err(format!("JSR (a,x) S={:04X}, want 01FE", cpu.s));
        }
        // The last two reads are the pointer; PC must be it.
        let n = reads.len();
        let ptr = u16::from_le_bytes([reads[n - 2].2, reads[n - 1].2]);
        if cpu.pc != ptr {
            return Err(format!("JSR (a,x) PC={:04X}, want pointer {ptr:04X}", cpu.pc));
        }
        return Ok(());
    }
    // (dp,X): reads are opcode, operand, pointer low, pointer high, then the operand access.
    let off = reads[1].2 as u16;
    let x = i.x & 0xFF;
    let lo_addr = if i.d & 0xFF == 0 { i.d | (off + x) & 0xFF } else { i.d.wrapping_add(off).wrapping_add(x) } as u32;
    let hi_addr = (lo_addr & 0xFF00) | ((lo_addr + 1) & 0xFF);
    let (_, a2, v2) = reads[2];
    let (_, a3, v3) = reads[3];
    if (a2, a3) != (lo_addr, hi_addr) {
        return Err(format!("(dp,X) pointer reads at {a2:06X}/{a3:06X}, want {lo_addr:06X}/{hi_addr:06X}"));
    }
    let ea = (i.dbr as u32) << 16 | u16::from_le_bytes([v2, v3]) as u32;
    let data_at = cycles[reads[3].0 + 1..].iter().find_map(|c| match *c {
        Cycle::Read(a, _) | Cycle::Write(a, _) => Some(a),
        Cycle::Idle => None,
    });
    if data_at != Some(ea) {
        return Err(format!("(dp,X) operand access at {data_at:06X?}, want {ea:06X}"));
    }
    Ok(())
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
            if let Err(e) = check_hardware_behaviour(t, &cpu, &bus.cycles) {
                r.state_fail += 1;
                if r.first_failure.is_none() {
                    r.first_failure = Some(format!("{} (erratum, hardware behaviour): {e}", t.name));
                }
            }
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
    if full && only.is_none() {
        assert_eq!(errata, SST_ERRATA_FULL, "the erratum classifier's count changed");
    }
}
