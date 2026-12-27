//! Roda os testes por instrução do SingleStepTests/65816 contra a CPU.
//!
//! Uso: `sst-65816 <pasta v1> [filtro]`, por exemplo `sst-65816 65816/v1 a9`.
//! Confere registradores, memória e a atividade do barramento ciclo a ciclo.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rayon::prelude::*;
use serde::Deserialize;
use snes_core::{Bus, Cpu, cpu::State};

#[derive(Deserialize)]
struct Test<'a> {
    name: &'a str,
    initial: Snapshot,
    #[serde(rename = "final")]
    expected: Snapshot,
    #[serde(borrow)]
    cycles: Vec<(Option<u32>, Option<u8>, &'a str)>,
}

#[derive(Deserialize)]
struct Snapshot {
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

impl Cycle {
    fn parse((addr, value, pins): &(Option<u32>, Option<u8>, &str)) -> Self {
        let pins = pins.as_bytes();
        // Sem VDA, VPA ou VPB não há acesso válido, só ciclo interno.
        if pins[..3] == *b"---" {
            return Self::Idle;
        }
        let (addr, value) = (addr.expect("endereço"), value.expect("valor"));
        if pins[3] == b'w' { Self::Write(addr, value) } else { Self::Read(addr, value) }
    }
}

struct TestBus {
    ram: Vec<u8>,
    cycles: Vec<Cycle>,
}

impl Bus for TestBus {
    fn read(&mut self, addr: u32) -> u8 {
        let value = self.ram[addr as usize];
        self.cycles.push(Cycle::Read(addr, value));
        value
    }

    fn write(&mut self, addr: u32, value: u8) {
        self.ram[addr as usize] = value;
        self.cycles.push(Cycle::Write(addr, value));
    }

    fn idle(&mut self) {
        self.cycles.push(Cycle::Idle);
    }
}

fn cpu_from(s: &Snapshot) -> Cpu {
    let mut cpu = Cpu::new();
    (cpu.a, cpu.x, cpu.y, cpu.s, cpu.d) = (s.a, s.x, s.y, s.s, s.d);
    (cpu.pc, cpu.pbr, cpu.dbr, cpu.p, cpu.e) = (s.pc, s.pbr, s.dbr, s.p, s.e != 0);
    cpu.normalize();
    cpu
}

fn run_test(bus: &mut TestBus, test: &Test) -> Result<(), String> {
    bus.cycles.clear();
    for &(addr, value) in &test.initial.ram {
        bus.ram[addr as usize] = value;
    }
    let mut cpu = cpu_from(&test.initial);
    let is_block_move = matches!(&test.name[..2], "44" | "54");
    loop {
        cpu.step(bus);
        // Nos testes de MVN e MVP o bloco inteiro conta como uma instrução.
        if !(is_block_move && cpu.a != 0xffff) {
            break;
        }
    }
    if cpu.state != State::Running {
        // WAI e STP registram também o primeiro ciclo já parado.
        let state = cpu.state;
        cpu.step(bus);
        assert_eq!(cpu.state, state);
        cpu.state = State::Running;
    }

    let mut errors = Vec::new();
    let regs = |s: &Snapshot| {
        format!(
            "pc={:02x}:{:04x} a={:04x} x={:04x} y={:04x} s={:04x} d={:04x} dbr={:02x} p={:02x} e={}",
            s.pbr, s.pc, s.a, s.x, s.y, s.s, s.d, s.dbr, s.p, s.e
        )
    };
    let e = &test.expected;
    let got = Snapshot {
        pc: cpu.pc,
        s: cpu.s,
        p: cpu.p,
        a: cpu.a,
        x: cpu.x,
        y: cpu.y,
        dbr: cpu.dbr,
        d: cpu.d,
        pbr: cpu.pbr,
        e: u8::from(cpu.e),
        ram: Vec::new(),
    };
    if regs(&got) != regs(e) {
        errors.push(format!("esperado {}\n    obtido   {}", regs(e), regs(&got)));
    }
    for &(addr, value) in &e.ram {
        let got = bus.ram[addr as usize];
        if got != value {
            errors.push(format!("ram[{addr:06x}] esperado {value:02x}, obtido {got:02x}"));
        }
    }
    let expected: Vec<_> = test.cycles.iter().map(Cycle::parse).collect();
    if expected != bus.cycles {
        errors.push(format!(
            "ciclos esperados {expected:x?}\n    obtidos          {:x?}",
            bus.cycles
        ));
    }

    // Devolve a RAM a zero para o próximo teste.
    for &(addr, _) in test.initial.ram.iter().chain(&e.ram) {
        bus.ram[addr as usize] = 0;
    }
    for cycle in &bus.cycles {
        if let Cycle::Write(addr, _) = *cycle {
            bus.ram[addr as usize] = 0;
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{}\n    {}\n    inicial  {}",
            test.name,
            errors.join("\n    "),
            regs(&test.initial)
        ))
    }
}

struct Outcome {
    file: String,
    total: usize,
    failed: usize,
    first_error: Option<String>,
}

fn run_file(bus: &mut TestBus, path: &Path) -> Outcome {
    let file = path.file_stem().unwrap().to_string_lossy().into_owned();
    let json = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{file}: {e}"));
    let tests: Vec<Test> = serde_json::from_str(&json).unwrap_or_else(|e| panic!("{file}: {e}"));
    let mut outcome = Outcome { file, total: tests.len(), failed: 0, first_error: None };
    for test in &tests {
        if let Err(error) = run_test(bus, test) {
            outcome.failed += 1;
            outcome.first_error.get_or_insert(error);
        }
    }
    outcome
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(dir) = args.next() else {
        eprintln!("uso: sst-65816 <pasta v1> [filtro]");
        return ExitCode::from(2);
    };
    let filter = args.next().unwrap_or_default();
    let mut files: Vec<PathBuf> = match std::fs::read_dir(&dir) {
        Ok(entries) => entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&filter)))
            .collect(),
        Err(error) => {
            eprintln!("não consegui abrir {dir}: {error}");
            return ExitCode::from(2);
        }
    };
    files.sort();
    if files.is_empty() {
        eprintln!("nenhum teste encontrado em {dir}");
        return ExitCode::from(2);
    }

    let new_bus = || TestBus { ram: vec![0; 1 << 24], cycles: Vec::new() };
    let outcomes: Vec<_> =
        files.par_iter().map_init(new_bus, |bus, path| run_file(bus, path)).collect();

    let (mut total, mut failed) = (0, 0);
    for outcome in &outcomes {
        total += outcome.total;
        failed += outcome.failed;
        if let Some(error) = &outcome.first_error {
            println!("{}: {} de {} falharam", outcome.file, outcome.failed, outcome.total);
            println!("  primeiro: {error}");
        }
    }
    println!("{} arquivos, {total} testes, {failed} falhas", outcomes.len());
    if failed == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
