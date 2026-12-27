//! Mede a CPU isolada, com um barramento mínimo.
//!
//! `cargo run --release -p snes-core --example bench`

use std::hint::black_box;
use std::time::Instant;

use snes_core::{Bus, Cpu, cpu::flag};

struct FlatBus {
    ram: Box<[u8; 0x1_0000]>,
    clocks: u64,
}

impl Bus for FlatBus {
    fn read(&mut self, addr: u32) -> u8 {
        self.clocks += 8;
        self.ram[addr as usize & 0xffff]
    }
    fn write(&mut self, addr: u32, value: u8) {
        self.clocks += 8;
        self.ram[addr as usize & 0xffff] = value;
    }
    fn idle(&mut self) {
        self.clocks += 6;
    }
}

fn main() {
    // Laço com carga, soma, RMW, chamada de sub-rotina e desvio.
    #[rustfmt::skip]
    let program = [
        0xb5, 0x10,       // 8000 LDA $10,X
        0x18,             // 8002 CLC
        0x7d, 0x00, 0x20, // 8003 ADC $2000,X
        0x9d, 0x00, 0x30, // 8006 STA $3000,X
        0xe6, 0x40,       // 8009 INC $40
        0x20, 0x20, 0x80, // 800b JSR $8020
        0xca,             // 800e DEX
        0xd0, 0xef,       // 800f BNE $8000
        0x80, 0xed,       // 8011 BRA $8000
    ];
    let mut ram = Box::new([0u8; 0x1_0000]);
    ram[0x8000..][..program.len()].copy_from_slice(&program);
    ram[0x8020..][..4].copy_from_slice(&[0x48, 0xb7, 0x50, 0x68]); // PHA; LDA [$50],Y; PLA
    ram[0x8024] = 0x60; // RTS

    let mut bus = FlatBus { ram, clocks: 0 };
    let mut cpu = Cpu::new();
    // A de 16 bits e X de 8: o STA indexado não alcança o próprio programa.
    (cpu.pc, cpu.s, cpu.x, cpu.p) = (0x8000, 0x1fff, 0xff, flag::X);
    const INSTRUCTIONS: u64 = 300_000_000;
    let start = Instant::now();
    for _ in 0..INSTRUCTIONS {
        cpu.step(&mut bus);
    }
    let elapsed = start.elapsed().as_secs_f64();
    black_box(&cpu);
    assert!((0x8000..0x8025).contains(&cpu.pc), "o programa saiu do laço");

    println!("{:.0} milhões de instruções/s", INSTRUCTIONS as f64 / elapsed / 1e6);
    println!("{:.0}x o tempo real do SNES", bus.clocks as f64 / 21_477_272.0 / elapsed);
}
