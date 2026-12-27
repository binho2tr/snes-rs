//! Roda os testes por instrução do SingleStepTests/spc700 contra o SPC700.
//!
//! Uso: `sst-spc700 <pasta v1>`. Confere registradores, memória e cada ciclo.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::Deserialize;
use snes_core::apu::smp::{Smp, SmpBus};

#[derive(Deserialize)]
struct Test<'a> {
    name: &'a str,
    initial: Snapshot,
    #[serde(rename = "final")]
    expected: Snapshot,
    #[serde(borrow)]
    cycles: Vec<(Option<u16>, Option<u8>, &'a str)>,
}

#[derive(Deserialize, Debug)]
struct Snapshot {
    pc: u16,
    a: u8,
    x: u8,
    y: u8,
    sp: u8,
    psw: u8,
    ram: Vec<(u16, u8)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Cycle {
    Read(u16),
    Write(u16, u8),
    Idle,
}

struct TestBus {
    ram: Vec<u8>,
    cycles: Vec<Cycle>,
}

impl SmpBus for TestBus {
    fn read(&mut self, addr: u16) -> u8 {
        self.cycles.push(Cycle::Read(addr));
        self.ram[usize::from(addr)]
    }
    fn write(&mut self, addr: u16, value: u8) {
        self.cycles.push(Cycle::Write(addr, value));
        self.ram[usize::from(addr)] = value;
    }
    fn idle(&mut self) {
        self.cycles.push(Cycle::Idle);
    }
}

fn run_test(bus: &mut TestBus, test: &Test) -> Result<(), String> {
    bus.ram.fill(0);
    bus.cycles.clear();
    for &(addr, value) in &test.initial.ram {
        bus.ram[usize::from(addr)] = value;
    }
    let s = &test.initial;
    let mut smp = Smp { a: s.a, x: s.x, y: s.y, sp: s.sp, psw: s.psw, pc: s.pc, halted: false };
    smp.step(bus);
    // SLEEP e STOP são registrados com alguns ciclos já parados.
    while smp.halted && bus.cycles.len() < test.cycles.len() {
        smp.step(bus);
    }
    let expected: Vec<Cycle> = test
        .cycles
        .iter()
        .map(|&(addr, value, kind)| match (kind, addr) {
            ("read", Some(addr)) => Cycle::Read(addr),
            ("write", Some(addr)) => Cycle::Write(addr, value.unwrap_or(0)),
            _ => Cycle::Idle,
        })
        .collect();
    let e = &test.expected;
    let registers = (smp.pc, smp.a, smp.x, smp.y, smp.sp, smp.psw);
    let ram_ok = e.ram.iter().all(|&(addr, value)| bus.ram[usize::from(addr)] == value);
    let cycles_ok =
        bus.cycles.starts_with(&expected) && (smp.halted || bus.cycles.len() == expected.len());
    if registers == (e.pc, e.a, e.x, e.y, e.sp, e.psw) && ram_ok && cycles_ok {
        return Ok(());
    }
    Err(format!(
        "{}\n  inicial  {s:x?}\n  esperado {e:x?}\n  obtido   {smp:x?}\n  ciclos esperados {expected:x?}\n  ciclos obtidos   {:x?}",
        test.name, bus.cycles
    ))
}

fn run_file(bus: &mut TestBus, path: &Path) -> (usize, usize) {
    let json = std::fs::read_to_string(path).expect("leitura do teste");
    let tests: Vec<Test> = serde_json::from_str(&json).expect("formato do teste");
    let mut failed = 0;
    for test in &tests {
        if let Err(error) = run_test(bus, test) {
            if failed == 0 {
                println!("{error}");
            }
            failed += 1;
        }
    }
    (tests.len(), failed)
}

fn main() -> ExitCode {
    let Some(dir) = std::env::args().nth(1) else {
        eprintln!("uso: sst-spc700 <pasta v1>");
        return ExitCode::from(2);
    };
    let mut files: Vec<PathBuf> = match std::fs::read_dir(&dir) {
        Ok(entries) => entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|x| x == "json"))
            .collect(),
        Err(error) => {
            eprintln!("não consegui abrir {dir}: {error}");
            return ExitCode::from(2);
        }
    };
    files.sort();
    let mut bus = TestBus { ram: vec![0; 0x1_0000], cycles: Vec::new() };
    let (mut total, mut failed) = (0, 0);
    for file in &files {
        let (tests, failures) = run_file(&mut bus, file);
        if failures != 0 {
            println!("{}: {failures} de {tests} falharam\n", file.display());
        }
        total += tests;
        failed += failures;
    }
    println!("{} arquivos, {total} testes, {failed} falhas", files.len());
    if failed == 0 && total != 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
