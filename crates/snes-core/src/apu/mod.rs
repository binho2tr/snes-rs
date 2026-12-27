//! Subsistema de som: SPC700, 64 KB de RAM, timers e DSP.
//!
//! Roda atrás da CPU principal e a alcança quando ela lê uma porta ou no fim do
//! quadro. Toda escrita nas portas leva o instante em que aconteceu, e o outro
//! lado só a enxerga a partir dali: alguns jogos dependem dessa precisão.

use crate::state::state;
pub mod dsp;
mod gauss;
pub mod smp;

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;

use dsp::Dsp;
use smp::{Smp, SmpBus};

/// Amostras por segundo num console real, um pouco acima dos 32000 nominais.
pub const SAMPLE_RATE: u32 = 32040;
/// O SPC700 executa 32 ciclos por amostra.
const CYCLES_PER_SECOND: u64 = SAMPLE_RATE as u64 * 32;

/// Programa de boot em `$FFC0`: mostra `$AA $BB`, recebe blocos pelas portas e
/// salta para o código do jogo.
#[rustfmt::skip]
const BOOT: [u8; 64] = [
    0xcd, 0xef,       // FFC0 MOV X,#$EF
    0xbd,             // FFC2 MOV SP,X
    0xe8, 0x00,       // FFC3 MOV A,#$00
    0xc6,             // FFC5 MOV (X),A       limpa $00-$EF
    0x1d,             // FFC6 DEC X
    0xd0, 0xfc,       // FFC7 BNE $FFC5
    0x8f, 0xaa, 0xf4, // FFC9 MOV $F4,#$AA
    0x8f, 0xbb, 0xf5, // FFCC MOV $F5,#$BB
    0x78, 0xcc, 0xf4, // FFCF CMP $F4,#$CC
    0xd0, 0xfb,       // FFD2 BNE $FFCF
    0xba, 0xf6,       // FFD4 MOVW YA,$F6      novo bloco: endereço
    0xda, 0x00,       // FFD6 MOVW $00,YA
    0xba, 0xf4,       // FFD8 MOVW YA,$F4
    0xc4, 0xf4,       // FFDA MOV $F4,A        confirma
    0xdd,             // FFDC MOV A,Y
    0x5d,             // FFDD MOV X,A          o jogo começa com A, X e Y em zero
    0xd0, 0x03,       // FFDE BNE $FFE3
    0x1f, 0x00, 0x00, // FFE0 JMP [$0000+X]    porta 1 em zero: executa
    0xeb, 0xf4,       // FFE3 MOV Y,$F4        espera o índice 0
    0xd0, 0xfc,       // FFE5 BNE $FFE3
    0x7e, 0xf4,       // FFE7 CMP Y,$F4
    0xd0, 0x0b,       // FFE9 BNE $FFF6
    0xe4, 0xf5,       // FFEB MOV A,$F5
    0xcb, 0xf4,       // FFED MOV $F4,Y
    0xd7, 0x00,       // FFEF MOV [$00]+Y,A
    0xfc,             // FFF1 INC Y
    0xd0, 0xf3,       // FFF2 BNE $FFE7
    0xab, 0x01,       // FFF4 INC $01
    0x10, 0xef,       // FFF6 BPL $FFE7        índice ainda não chegou
    0x7e, 0xf4,       // FFF8 CMP Y,$F4
    0x10, 0xeb,       // FFFA BPL $FFE7
    0x2f, 0xd6,       // FFFC BRA $FFD4        índice saltou: bloco novo
    0xc0, 0xff,       // FFFE vetor de reset
];

/// Ciclo do SPC700 no instante `clock` de um relógio de `frequency` Hz.
pub(crate) fn cycle_at(clock: u64, frequency: u64) -> u64 {
    // Em segundos inteiros e resto, para a conta não estourar 64 bits.
    let (seconds, rest) = (clock / frequency, clock % frequency);
    seconds * CYCLES_PER_SECOND + rest * CYCLES_PER_SECOND / frequency
}

#[derive(Clone)]
pub struct Apu {
    pub smp: Smp,
    pub(crate) bus: Bus,
    /// Leituras das portas pela CPU, para diagnosticar jogos parados.
    pub port_reads: u64,
}

/// Tudo o que o SPC700 acessa.
#[derive(Clone)]
pub(crate) struct Bus {
    ram: Box<[u8; 0x1_0000]>,
    dsp: Dsp,
    dsp_addr: u8,
    timers: [Timer; 3],
    from_cpu: Ports,
    to_cpu: Ports,
    boot_rom: bool,
    /// Ciclos executados desde o reset.
    cycles: u64,
    samples: Vec<[i16; 2]>,
}

/// As quatro portas num dos sentidos, com as escritas ainda não vistas pelo
/// outro lado e o ciclo do SPC700 em que cada uma aconteceu.
#[derive(Clone, Default)]
struct Ports {
    visible: [u8; 4],
    pending: VecDeque<(u64, u8, u8)>,
}

impl Ports {
    fn write(&mut self, cycle: u64, port: usize, value: u8) {
        self.pending.push_back((cycle, port as u8, value));
    }

    /// Torna visível o que foi escrito até `cycle`.
    fn advance(&mut self, cycle: u64) {
        while let Some(&(written, port, value)) = self.pending.front()
            && written <= cycle
        {
            self.visible[usize::from(port)] = value;
            self.pending.pop_front();
        }
    }

    fn read(&mut self, cycle: u64, port: usize) -> u8 {
        self.advance(cycle);
        self.visible[port]
    }
}

#[derive(Clone, Copy, Default)]
struct Timer {
    enabled: bool,
    /// Zero vale 256.
    target: u8,
    divider: u8,
    /// Contador de 4 bits, zerado pela leitura.
    output: u8,
}

impl Timer {
    fn tick(&mut self) {
        if self.enabled {
            self.divider = self.divider.wrapping_add(1);
            if self.divider == self.target {
                self.divider = 0;
                self.output = (self.output + 1) & 0x0f;
            }
        }
    }

    fn enable(&mut self, on: bool) {
        if on && !self.enabled {
            self.divider = 0;
            self.output = 0;
        }
        self.enabled = on;
    }
}

impl Default for Apu {
    fn default() -> Self {
        let bus = Bus {
            ram: Box::new([0; 0x1_0000]),
            dsp: Dsp::default(),
            dsp_addr: 0,
            timers: [Timer::default(); 3],
            from_cpu: Ports::default(),
            to_cpu: Ports::default(),
            boot_rom: true,
            cycles: 0,
            samples: Vec::new(),
        };
        Self { smp: Smp { pc: 0xffc0, ..Smp::default() }, bus, port_reads: 0 }
    }
}

impl Apu {
    pub fn ram(&self) -> &[u8; 0x1_0000] {
        &self.bus.ram
    }

    /// Amostras produzidas desde a última chamada, a `SAMPLE_RATE` por segundo.
    pub fn take_samples(&mut self) -> Vec<[i16; 2]> {
        core::mem::take(&mut self.bus.samples)
    }

    /// Executa até `cycle`, terminando a instrução em andamento.
    pub(crate) fn run_until(&mut self, cycle: u64) {
        while self.bus.cycles < cycle {
            self.smp.step(&mut self.bus);
        }
    }

    /// Leitura de uma porta pela CPU principal.
    pub(crate) fn read(&mut self, cycle: u64, port: u32) -> u8 {
        self.port_reads += 1;
        self.run_until(cycle);
        self.bus.to_cpu.read(cycle, port as usize & 3)
    }

    /// Escrita numa porta, com o ciclo do SPC700 em andamento.
    ///
    /// Ela só vale para acessos do ciclo seguinte em diante. Arredondar para trás
    /// quebra ActRaiser 2: o driver dele confirma um byte antes de
    /// lê-lo, e a CPU escreve o próximo cerca de 1 clock depois dessa leitura.
    pub(crate) fn write(&mut self, cycle: u64, port: u32, value: u8) {
        self.bus.from_cpu.write(cycle + 1, port as usize & 3, value);
    }
}

impl Bus {
    #[inline]
    fn cycle(&mut self) {
        self.cycles += 1;
        if self.cycles.is_multiple_of(16) {
            self.timers[2].tick(); // 64 kHz
            if self.cycles.is_multiple_of(128) {
                self.timers[0].tick(); // 8 kHz
                self.timers[1].tick();
            }
            if self.cycles.is_multiple_of(32) {
                let sample = self.dsp.sample(&mut self.ram);
                self.samples.push(sample);
            }
        }
    }

    fn write_register(&mut self, reg: usize, value: u8) {
        match reg {
            0x1 => {
                for (i, timer) in self.timers.iter_mut().enumerate() {
                    timer.enable(value >> i & 1 != 0);
                }
                self.from_cpu.advance(self.cycles);
                if value & 0x10 != 0 {
                    self.from_cpu.visible[..2].fill(0);
                }
                if value & 0x20 != 0 {
                    self.from_cpu.visible[2..].fill(0);
                }
                self.boot_rom = value & 0x80 != 0;
            }
            0x2 => self.dsp_addr = value,
            0x3 => self.dsp.write(self.dsp_addr, value),
            0x4..=0x7 => self.to_cpu.write(self.cycles, reg - 0x4, value),
            0xa..=0xc => self.timers[reg - 0xa].target = value,
            _ => {}
        }
    }
}

impl SmpBus for Bus {
    #[inline]
    fn read(&mut self, addr: u16) -> u8 {
        self.cycle();
        match addr {
            0xf0 | 0xf1 | 0xfa..=0xfc => 0, // Só de escrita
            0xf2 => self.dsp_addr,
            0xf3 => self.dsp.read(self.dsp_addr),
            0xf4..=0xf7 => self.from_cpu.read(self.cycles, usize::from(addr - 0xf4)),
            0xfd..=0xff => core::mem::take(&mut self.timers[usize::from(addr - 0xfd)].output),
            0xffc0.. if self.boot_rom => BOOT[usize::from(addr - 0xffc0)],
            _ => self.ram[usize::from(addr)],
        }
    }

    #[inline]
    fn write(&mut self, addr: u16, value: u8) {
        self.cycle();
        // A RAM recebe a escrita mesmo sob os registradores e o boot.
        self.ram[usize::from(addr)] = value;
        if let 0xf0..=0xff = addr {
            self.write_register(usize::from(addr - 0xf0), value);
        }
    }

    fn idle(&mut self) {
        self.cycle();
    }
}

state!(Apu { smp, bus, port_reads });
state!(Bus { ram, dsp, dsp_addr, timers, from_cpu, to_cpu, boot_rom, cycles, samples });
state!(Ports { visible, pending });
state!(Timer { enabled, target, divider, output });
