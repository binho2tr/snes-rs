//! CPU 65C816 com precisão de ciclo.
//!
//! Cada ciclo da CPU gera exatamente uma chamada ao [`Bus`]: `read`, `write` ou
//! `idle`. A CPU não conhece os clocks do SNES; quem cobra 6, 8 ou 12 master
//! clocks por acesso (e avança PPU, timers e DMA) é o barramento.

use crate::state::{state, state_enum};
mod addressing;
mod alu;
mod execute;

/// O que a CPU enxerga do resto do console.
pub trait Bus {
    /// Ciclo de leitura. `addr` tem 24 bits.
    fn read(&mut self, addr: u32) -> u8;
    /// Ciclo de escrita. `addr` tem 24 bits.
    fn write(&mut self, addr: u32, value: u8);
    /// Ciclo interno, sem acesso válido ao barramento (VDA = VPA = 0).
    fn idle(&mut self);
    /// Nível da linha NMI (`true` = ativa). A CPU detecta a borda.
    fn nmi_line(&self) -> bool {
        false
    }
    /// Nível da linha IRQ (`true` = ativa).
    fn irq_line(&self) -> bool {
        false
    }
}

/// Bits do registrador P.
pub mod flag {
    pub const C: u8 = 0x01;
    pub const Z: u8 = 0x02;
    pub const I: u8 = 0x04;
    pub const D: u8 = 0x08;
    /// Índices de 8 bits (modo nativo).
    pub const X: u8 = 0x10;
    /// Break (modo de emulação; mesmo bit de `X`).
    pub const B: u8 = 0x10;
    /// Acumulador e memória de 8 bits.
    pub const M: u8 = 0x20;
    pub const V: u8 = 0x40;
    pub const N: u8 = 0x80;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Running,
    /// Parada por `WAI`, até uma interrupção.
    Waiting,
    /// Parada por `STP`, até um reset.
    Stopped,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cpu {
    pub a: u16,
    pub x: u16,
    pub y: u16,
    pub s: u16,
    pub d: u16,
    pub pc: u16,
    pub pbr: u8,
    pub dbr: u8,
    pub p: u8,
    pub e: bool,
    pub state: State,

    nmi_prev: bool,
    nmi_latch: bool,
    // Amostra feita no início do ciclo mais recente. Quando a instrução acaba,
    // ela reflete o estado antes do último ciclo, que é o ponto em que o
    // hardware decide se atende uma interrupção. O atraso de uma instrução após
    // CLI, SEI e PLP sai daqui, sem caso especial.
    poll_nmi: bool,
    poll_irq: bool,
}

impl Cpu {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sequência de reset: modo de emulação e salto pelo vetor `$00FFFC`.
    pub fn reset<B: Bus>(&mut self, bus: &mut B) {
        self.e = true;
        self.p = (self.p | flag::M | flag::X | flag::I) & !flag::D;
        self.d = 0;
        self.dbr = 0;
        self.pbr = 0;
        self.state = State::Running;
        self.normalize();
        self.idle(bus);
        self.idle(bus);
        // O reset percorre a pilha como uma interrupção, mas só lendo.
        for _ in 0..3 {
            self.read(bus, u32::from(self.s));
            self.s = 0x0100 | (self.s.wrapping_sub(1) & 0xff);
        }
        self.pc = self.read_vector(bus, 0xfffc);
        self.nmi_latch = false;
        self.poll_nmi = false;
        self.poll_irq = false;
    }

    /// Executa uma instrução, a entrada de uma interrupção ou, com a CPU
    /// parada, um único ciclo ocioso.
    pub fn step<B: Bus>(&mut self, bus: &mut B) {
        match self.state {
            State::Running => {}
            State::Stopped => return self.idle(bus),
            State::Waiting => {
                self.idle(bus);
                // WAI acorda com IRQ mesmo com I = 1; nesse caso a execução
                // apenas segue na próxima instrução. O ciclo a mais amostra a
                // linha de novo, para a interrupção entrar antes dela.
                let nmi_edge = bus.nmi_line() && !self.nmi_prev;
                if self.nmi_latch || nmi_edge || bus.irq_line() {
                    self.state = State::Running;
                    self.idle(bus);
                }
                return;
            }
        }
        if self.poll_nmi || self.poll_irq {
            self.interrupt(bus);
        } else {
            let opcode = self.fetch(bus);
            self.execute(bus, opcode);
        }
    }

    fn interrupt<B: Bus>(&mut self, bus: &mut B) {
        self.read(bus, self.pc_addr());
        self.idle(bus);
        let nmi = self.nmi_latch;
        if nmi {
            self.nmi_latch = false;
        }
        let vector = match (self.e, nmi) {
            (false, true) => 0xffea,
            (false, false) => 0xffee,
            (true, true) => 0xfffa,
            (true, false) => 0xfffe,
        };
        // No modo de emulação, B = 0 na pilha diferencia IRQ de BRK.
        let p = if self.e { self.p & !flag::B } else { self.p };
        self.enter_vector(bus, vector, p);
    }

    /// Parte comum a BRK, COP, IRQ e NMI: salva o estado e salta pelo vetor.
    fn enter_vector<B: Bus>(&mut self, bus: &mut B, vector: u16, pushed_p: u8) {
        if !self.e {
            self.push8(bus, self.pbr);
        }
        self.push16(bus, self.pc);
        self.push8(bus, pushed_p);
        self.p = (self.p | flag::I) & !flag::D;
        self.pbr = 0;
        self.pc = self.read_vector(bus, vector);
    }

    fn read_vector<B: Bus>(&mut self, bus: &mut B, vector: u16) -> u16 {
        let lo = self.read(bus, u32::from(vector));
        let hi = self.read(bus, u32::from(vector) + 1);
        u16::from_le_bytes([lo, hi])
    }

    // --- Ciclos -----------------------------------------------------------

    #[inline(always)]
    fn sample_interrupts<B: Bus>(&mut self, bus: &B) {
        let nmi = bus.nmi_line();
        self.nmi_latch |= nmi && !self.nmi_prev;
        self.nmi_prev = nmi;
        self.poll_nmi = self.nmi_latch;
        self.poll_irq = bus.irq_line() && self.p & flag::I == 0;
    }

    #[inline(always)]
    fn read<B: Bus>(&mut self, bus: &mut B, addr: u32) -> u8 {
        self.sample_interrupts(bus);
        bus.read(addr)
    }

    #[inline(always)]
    fn write<B: Bus>(&mut self, bus: &mut B, addr: u32, value: u8) {
        self.sample_interrupts(bus);
        bus.write(addr, value);
    }

    #[inline(always)]
    fn idle<B: Bus>(&mut self, bus: &mut B) {
        self.sample_interrupts(bus);
        bus.idle();
    }

    // --- Registradores ----------------------------------------------------

    #[inline(always)]
    fn pc_addr(&self) -> u32 {
        u32::from(self.pbr) << 16 | u32::from(self.pc)
    }

    /// Acumulador e memória em 8 bits?
    #[inline(always)]
    fn m8(&self) -> bool {
        self.p & flag::M != 0
    }

    /// Índices em 8 bits?
    #[inline(always)]
    fn x8(&self) -> bool {
        self.p & flag::X != 0
    }

    #[inline(always)]
    fn set_flag(&mut self, mask: u8, on: bool) {
        self.p = if on { self.p | mask } else { self.p & !mask };
    }

    #[inline(always)]
    fn set_nz(&mut self, value: u16, eight: bool) {
        let (zero, negative) = if eight {
            (value & 0xff == 0, value & 0x80 != 0)
        } else {
            (value == 0, value & 0x8000 != 0)
        };
        self.set_flag(flag::Z, zero);
        self.set_flag(flag::N, negative);
    }

    /// Escreve A preservando o byte alto (registrador B) no modo de 8 bits.
    #[inline(always)]
    fn set_a(&mut self, value: u16) {
        self.a = if self.m8() { self.a & 0xff00 | value & 0xff } else { value };
    }

    /// Restaura as invariantes de tamanho após mudanças em P ou E.
    pub fn normalize(&mut self) {
        if self.e {
            self.p |= flag::M | flag::X;
            self.s = 0x0100 | self.s & 0xff;
        }
        if self.x8() {
            self.x &= 0xff;
            self.y &= 0xff;
        }
    }

    fn set_p(&mut self, value: u8) {
        self.p = value;
        self.normalize();
    }

    // --- Pilha ------------------------------------------------------------

    /// Push das instruções herdadas do 6502: preso à página 1 em emulação.
    fn push8<B: Bus>(&mut self, bus: &mut B, value: u8) {
        self.write(bus, u32::from(self.s), value);
        self.s = self.s.wrapping_sub(1);
        if self.e {
            self.s = 0x0100 | self.s & 0xff;
        }
    }

    fn push16<B: Bus>(&mut self, bus: &mut B, value: u16) {
        self.push8(bus, (value >> 8) as u8);
        self.push8(bus, value as u8);
    }

    fn pull8<B: Bus>(&mut self, bus: &mut B) -> u8 {
        self.s = self.s.wrapping_add(1);
        if self.e {
            self.s = 0x0100 | self.s & 0xff;
        }
        self.read(bus, u32::from(self.s))
    }

    fn pull16<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let lo = self.pull8(bus);
        let hi = self.pull8(bus);
        u16::from_le_bytes([lo, hi])
    }

    /// Push das instruções novas do 65C816: usa S com 16 bits mesmo em
    /// emulação. Quem chama precisa de `normalize` ao final da instrução.
    fn push8_new<B: Bus>(&mut self, bus: &mut B, value: u8) {
        self.write(bus, u32::from(self.s), value);
        self.s = self.s.wrapping_sub(1);
    }

    fn push16_new<B: Bus>(&mut self, bus: &mut B, value: u16) {
        self.push8_new(bus, (value >> 8) as u8);
        self.push8_new(bus, value as u8);
    }

    fn pull8_new<B: Bus>(&mut self, bus: &mut B) -> u8 {
        self.s = self.s.wrapping_add(1);
        self.read(bus, u32::from(self.s))
    }

    fn pull16_new<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let lo = self.pull8_new(bus);
        let hi = self.pull8_new(bus);
        u16::from_le_bytes([lo, hi])
    }
}

state!(Cpu { a, x, y, s, d, pc, pbr, dbr, p, e, state, nmi_prev, nmi_latch, poll_nmi, poll_irq });
state_enum!(State { Running, Waiting, Stopped });
