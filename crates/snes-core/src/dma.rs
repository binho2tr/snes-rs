//! DMA e HDMA: 8 canais entre o barramento A (24 bits) e o B (`$21xx`).

use crate::state::state;
use crate::system::System;

#[derive(Clone, Copy)]
pub(crate) struct Channel {
    /// `$43x0`: direção, modo indireto, passo do endereço e padrão.
    control: u8,
    /// `$43x1`: registrador `$21xx`.
    port: u8,
    /// `$43x2-3`
    source: u16,
    /// `$43x4`
    source_bank: u8,
    /// `$43x5-6`: bytes restantes no DMA, endereço indireto no HDMA.
    count: u16,
    /// `$43x7`
    indirect_bank: u8,
    /// `$43x8-9`: posição na tabela do HDMA.
    table: u16,
    /// `$43xA`: linhas restantes e bit de repetição.
    lines: u8,
    unused: u8,

    hdma_done: bool,
    hdma_transfer: bool,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            control: 0xff,
            port: 0xff,
            source: 0xffff,
            source_bank: 0xff,
            count: 0xffff,
            indirect_bank: 0xff,
            table: 0xffff,
            lines: 0xff,
            unused: 0xff,
            hdma_done: false,
            hdma_transfer: false,
        }
    }
}

/// Deslocamento do registrador B a cada byte, por modo.
const PATTERN: [[u8; 4]; 8] = [
    [0, 0, 0, 0],
    [0, 1, 0, 1],
    [0, 0, 0, 0],
    [0, 0, 1, 1],
    [0, 1, 2, 3],
    [0, 1, 0, 1],
    [0, 0, 0, 0],
    [0, 0, 1, 1],
];
/// Bytes que o HDMA transfere por linha, por modo.
const UNIT: [usize; 8] = [1, 2, 2, 4, 4, 4, 2, 4];

fn set_low(word: &mut u16, value: u8) {
    *word = *word & 0xff00 | u16::from(value);
}

fn set_high(word: &mut u16, value: u8) {
    *word = *word & 0x00ff | u16::from(value) << 8;
}

impl Channel {
    pub fn read(&self, reg: u32) -> Option<u8> {
        Some(match reg & 0xf {
            0x0 => self.control,
            0x1 => self.port,
            0x2 => self.source as u8,
            0x3 => (self.source >> 8) as u8,
            0x4 => self.source_bank,
            0x5 => self.count as u8,
            0x6 => (self.count >> 8) as u8,
            0x7 => self.indirect_bank,
            0x8 => self.table as u8,
            0x9 => (self.table >> 8) as u8,
            0xa => self.lines,
            0xb | 0xf => self.unused,
            _ => return None,
        })
    }

    pub fn write(&mut self, reg: u32, value: u8) {
        match reg & 0xf {
            0x0 => self.control = value,
            0x1 => self.port = value,
            0x2 => set_low(&mut self.source, value),
            0x3 => set_high(&mut self.source, value),
            0x4 => self.source_bank = value,
            0x5 => set_low(&mut self.count, value),
            0x6 => set_high(&mut self.count, value),
            0x7 => self.indirect_bank = value,
            0x8 => set_low(&mut self.table, value),
            0x9 => set_high(&mut self.table, value),
            0xa => self.lines = value,
            0xb | 0xf => self.unused = value,
            _ => {}
        }
    }

    fn mode(&self) -> usize {
        usize::from(self.control & 7)
    }

    fn indirect(&self) -> bool {
        self.control & 0x40 != 0
    }

    fn b_port(&self, index: usize) -> u8 {
        self.port.wrapping_add(PATTERN[self.mode()][index & 3])
    }
}

impl System {
    /// DMA de uso geral dos canais em `dma_request`. A CPU fica parada.
    pub(crate) fn run_dma(&mut self) {
        self.advance(8);
        for ch in 0..8 {
            let bit = 1 << ch;
            if self.dma_request & bit == 0 {
                continue;
            }
            self.advance(8);
            for index in 0.. {
                let c = self.dma[ch];
                let addr = u32::from(c.source_bank) << 16 | u32::from(c.source);
                self.dma_byte(c.control, addr, c.b_port(index));
                let c = &mut self.dma[ch];
                match c.control >> 3 & 3 {
                    0 => c.source = c.source.wrapping_add(1),
                    2 => c.source = c.source.wrapping_sub(1),
                    _ => {}
                }
                // Contagem inicial zero significa 65536 bytes.
                c.count = c.count.wrapping_sub(1);
                if c.count == 0 {
                    break;
                }
                if self.hdma_init || self.hdma_run {
                    self.run_hdma();
                    // O HDMA toma o canal se os dois usarem o mesmo.
                    if self.dma_request & bit == 0 {
                        break;
                    }
                }
            }
            self.dma_request &= !bit;
        }
    }

    pub(crate) fn run_hdma(&mut self) {
        if core::mem::take(&mut self.hdma_init) {
            self.hdma_start_frame();
        }
        if core::mem::take(&mut self.hdma_run) {
            self.hdma_line();
        }
    }

    fn hdma_start_frame(&mut self) {
        for c in &mut self.dma {
            c.hdma_done = false;
            c.hdma_transfer = false;
        }
        if self.hdma_enable == 0 {
            return;
        }
        self.advance(8);
        for ch in 0..8 {
            if self.hdma_enable & 1 << ch != 0 {
                self.dma_request &= !(1 << ch);
                let c = &mut self.dma[ch];
                c.table = c.source;
                c.lines = 0;
                self.hdma_reload(ch);
            }
        }
    }

    fn hdma_active(&self, ch: usize) -> bool {
        self.hdma_enable & 1 << ch != 0 && !self.dma[ch].hdma_done
    }

    /// Um hblank: primeiro todas as transferências, depois todas as tabelas.
    fn hdma_line(&mut self) {
        if !(0..8).any(|ch| self.hdma_active(ch)) {
            return;
        }
        self.advance(8);
        for ch in 0..8 {
            if !self.hdma_active(ch) {
                continue;
            }
            self.dma_request &= !(1 << ch);
            if !self.dma[ch].hdma_transfer {
                continue;
            }
            for index in 0..UNIT[self.dma[ch].mode()] {
                let c = &mut self.dma[ch];
                let (bank, addr) = if c.indirect() {
                    (c.indirect_bank, &mut c.count)
                } else {
                    (c.source_bank, &mut c.table)
                };
                let full = u32::from(bank) << 16 | u32::from(*addr);
                *addr = addr.wrapping_add(1);
                let (control, port) = (c.control, c.b_port(index));
                self.dma_byte(control, full, port);
            }
        }
        for ch in 0..8 {
            if self.hdma_active(ch) {
                let c = &mut self.dma[ch];
                c.lines = c.lines.wrapping_sub(1);
                c.hdma_transfer = c.lines & 0x80 != 0;
                self.hdma_reload(ch);
            }
        }
    }

    /// Lê a próxima entrada da tabela quando a atual acaba. A leitura do
    /// contador acontece toda linha, usada ou não.
    fn hdma_reload(&mut self, ch: usize) {
        let lines = self.hdma_table_byte(ch, false);
        if self.dma[ch].lines & 0x7f != 0 {
            return;
        }
        let c = &mut self.dma[ch];
        c.table = c.table.wrapping_add(1);
        c.lines = lines;
        c.hdma_done = lines == 0;
        c.hdma_transfer = lines != 0;
        if c.indirect() {
            let low = self.hdma_table_byte(ch, true);
            let is_last = !(ch + 1..8).any(|other| self.hdma_active(other));
            if lines == 0 && is_last {
                // O último canal a terminar lê só um byte do ponteiro.
                self.dma[ch].count = u16::from(low) << 8;
                return;
            }
            let high = self.hdma_table_byte(ch, true);
            self.dma[ch].count = u16::from_le_bytes([low, high]);
        }
    }

    fn hdma_table_byte(&mut self, ch: usize, advance_table: bool) -> u8 {
        let c = &mut self.dma[ch];
        let addr = u32::from(c.source_bank) << 16 | u32::from(c.table);
        if advance_table {
            c.table = c.table.wrapping_add(1);
        }
        self.advance(4);
        let value = self.read_a_bus(addr);
        self.advance(4);
        value
    }

    /// Transfere um byte em 8 clocks, no sentido dado pelo bit 7 do controle.
    fn dma_byte(&mut self, control: u8, addr: u32, port: u8) {
        // A WRAM não pode ler e escrever ao mesmo tempo pelos dois barramentos.
        let bank = addr >> 16;
        let is_wram = bank & 0xfe == 0x7e || bank & 0x40 == 0 && addr & 0xe000 == 0;
        let conflict = port == 0x80 && is_wram;
        self.advance(4);
        if control & 0x80 == 0 {
            let value = self.read_a_bus(addr);
            self.advance(4);
            if !conflict {
                self.write_b_bus(port, value);
            }
        } else {
            let value = if conflict { self.mdr } else { self.read_b_bus(port) };
            self.mdr = value;
            self.advance(4);
            if !is_a_bus_blocked(addr) {
                self.write_memory(addr, value);
            }
        }
    }

    fn read_a_bus(&mut self, addr: u32) -> u8 {
        self.mdr = if is_a_bus_blocked(addr) { 0 } else { self.read_memory(addr) };
        self.mdr
    }
}

/// O DMA não alcança o barramento B nem os registradores da CPU pelo lado A.
fn is_a_bus_blocked(addr: u32) -> bool {
    addr & 0x40_0000 == 0
        && matches!(addr & 0xffff, 0x2100..=0x21ff | 0x4000..=0x41ff | 0x4200..=0x421f | 0x4300..=0x437f)
}

state!(Channel {
    control,
    port,
    source,
    source_bank,
    count,
    indirect_bank,
    table,
    lines,
    unused,
    hdma_done,
    hdma_transfer
});
