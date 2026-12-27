//! SA-1: um segundo 65C816 no cartucho, a 10,7 MHz, com mapeador de ROM, DMA,
//! conversão de gráficos, aritmética e timers próprios.
//!
//! As disputas de memória com a CPU principal não atrasam nenhuma das duas.

use crate::cpu::{Bus, Cpu};
use crate::state::state;

/// Interrupções, no lugar que ocupam em todos os registradores de controle.
mod irq {
    pub const OTHER_CPU: u8 = 0x80;
    pub const TIMER: u8 = 0x40;
    /// Fim do DMA e, do lado da CPU principal, conversão de gráficos pronta.
    pub const DMA: u8 = 0x20;
    pub const NMI: u8 = 0x10;
}

const IRAM_SIZE: usize = 0x800;

/// ROM e BW-RAM do cartucho, com tamanhos em potência de 2.
pub(crate) struct Memory<'a> {
    pub rom: &'a [u8],
    pub bwram: &'a mut [u8],
}

#[derive(Clone)]
pub(crate) struct Sa1 {
    cpu: Cpu,
    regs: Registers,
}

#[derive(Clone)]
struct Registers {
    iram: [u8; IRAM_SIZE],
    clock: u64,

    /// `$2200`: reset e espera do SA-1.
    control: u8,
    /// Acabou de sair do reset.
    starting: bool,
    message_to_sa1: u8,
    message_to_snes: u8,
    sa1_flags: u8,
    sa1_enable: u8,
    snes_flags: u8,
    snes_enable: u8,
    /// Reset, NMI e IRQ do SA-1.
    sa1_vectors: [u16; 3],
    /// `$2209`: troca dos vetores da CPU principal.
    snes_control: u8,
    /// NMI e IRQ da CPU principal, quando trocados.
    snes_vectors: [u16; 2],

    /// Bloco de 1 MB de cada quarto da ROM.
    rom_blocks: [u8; 4],
    /// Janelas de 8 KB em `$6000`.
    snes_bwram_block: u8,
    sa1_bwram_block: u8,
    write_enable: [bool; 2],
    protected_size: u8,
    bitmap_2bpp: bool,

    timer_control: u8,
    timer_h: u16,
    timer_v: u16,
    h_compare: u16,
    v_compare: u16,
    h_latch: u16,
    v_latch: u16,
    lines: u16,

    dma_control: u8,
    /// `$2231`: tamanho e profundidade da conversão.
    convert_mode: u8,
    dma_source: u32,
    dma_dest: u32,
    dma_count: u16,
    /// A CPU principal está lendo gráficos convertidos pela BW-RAM.
    converting: bool,
    bitmap_file: [u8; 16],
    convert_line: u16,

    math_control: u8,
    math_a: u16,
    math_b: u16,
    /// 40 bits.
    math_result: u64,
    math_overflow: bool,

    bits_auto: bool,
    bits_length: u8,
    bits_addr: u32,
    bits_offset: u8,
}

fn set_byte(value: &mut u32, index: u32, byte: u8) {
    *value = *value & !(0xff << (index * 8)) | u32::from(byte) << (index * 8);
}

fn set_byte16(value: &mut u16, index: u16, byte: u8) {
    *value = *value & !(0xff << (index * 8)) | u16::from(byte) << (index * 8);
}

impl Sa1 {
    pub fn new(pal: bool) -> Self {
        let regs = Registers {
            iram: [0; IRAM_SIZE],
            clock: 0,
            control: 0x20,
            starting: false,
            message_to_sa1: 0,
            message_to_snes: 0,
            sa1_flags: 0,
            sa1_enable: 0,
            snes_flags: 0,
            snes_enable: 0,
            sa1_vectors: [0; 3],
            snes_control: 0,
            snes_vectors: [0; 2],
            rom_blocks: [0, 1, 2, 3],
            snes_bwram_block: 0,
            sa1_bwram_block: 0,
            write_enable: [false; 2],
            protected_size: 0x0f,
            bitmap_2bpp: false,
            timer_control: 0,
            timer_h: 0,
            timer_v: 0,
            h_compare: 0,
            v_compare: 0,
            h_latch: 0,
            v_latch: 0,
            lines: if pal { 312 } else { 262 },
            dma_control: 0,
            convert_mode: 0,
            dma_source: 0,
            dma_dest: 0,
            dma_count: 0,
            converting: false,
            bitmap_file: [0; 16],
            convert_line: 0,
            math_control: 0,
            math_a: 0,
            math_b: 0,
            math_result: 0,
            math_overflow: false,
            bits_auto: false,
            bits_length: 16,
            bits_addr: 0,
            bits_offset: 0,
        };
        Self { cpu: Cpu::new(), regs }
    }

    /// Executa até o instante `clock` do console.
    pub fn run_until(&mut self, clock: u64, memory: Memory) {
        let mut bus = Sa1Bus { regs: &mut self.regs, memory };
        while bus.regs.clock < clock {
            if bus.regs.control & 0x60 != 0 {
                // Em reset ou em espera: só o tempo passa.
                bus.regs.tick((clock - bus.regs.clock) as u32 & !1);
                bus.regs.clock = clock;
                return;
            }
            if core::mem::take(&mut bus.regs.starting) {
                self.cpu = Cpu::new();
                self.cpu.reset(&mut bus);
            }
            self.cpu.step(&mut bus);
        }
    }

    // --- Lado da CPU principal --------------------------------------------

    pub fn irq(&self) -> bool {
        self.regs.snes_flags & self.regs.snes_enable != 0
    }

    /// Leitura sem efeitos colaterais: ROM, I-RAM e BW-RAM.
    pub fn peek(&self, addr: u32, rom: &[u8], bwram: &[u8]) -> Option<u8> {
        let (bank, offset) = (addr >> 16, addr & 0xffff);
        if let Some(index) = self.regs.rom_index(addr) {
            return Some(match self.regs.swapped_vector(addr) {
                Some(byte) => byte,
                None => rom[index & (rom.len() - 1)],
            });
        }
        if bank & 0x40 == 0 && (0x3000..0x3800).contains(&offset) {
            return Some(self.regs.iram[(offset & 0x7ff) as usize]);
        }
        let index = self.regs.snes_bwram_index(addr)?;
        Some(bwram[index & (bwram.len() - 1)])
    }

    pub fn read(&mut self, addr: u32, rom: &[u8], bwram: &[u8]) -> Option<u8> {
        let (bank, offset) = (addr >> 16, addr & 0xffff);
        if bank & 0x40 == 0 && offset == 0x2300 {
            let r = &self.regs;
            return Some(r.snes_flags | r.snes_control & 0x50 | r.message_to_snes);
        }
        if self.regs.converting && bank & 0xf0 == 0x40 {
            return Some(self.regs.converted_byte(addr, bwram));
        }
        self.peek(addr, rom, bwram)
    }

    pub fn write(&mut self, addr: u32, value: u8, memory: Memory) {
        let (bank, offset) = (addr >> 16, addr & 0xffff);
        if bank & 0x40 == 0 {
            match offset {
                0x2200..=0x23ff => return self.regs.write_snes(offset, value, memory),
                0x3000..=0x37ff => self.regs.iram[(offset & 0x7ff) as usize] = value,
                _ => {}
            }
        }
        if let Some(index) = self.regs.snes_bwram_index(addr) {
            self.regs.write_bwram(index, value, memory.bwram);
        }
    }
}

impl Registers {
    // --- Mapas ------------------------------------------------------------

    /// ROM, igual para as duas CPUs.
    fn rom_index(&self, addr: u32) -> Option<usize> {
        let (bank, offset) = (addr >> 16, addr & 0xffff);
        let index = if bank >= 0xc0 {
            let block = u32::from(self.rom_blocks[(bank >> 4 & 3) as usize] & 7);
            block << 20 | addr & 0xf_ffff
        } else if bank & 0x40 == 0 && offset >= 0x8000 {
            let quarter = bank >> 6 & 2 | bank >> 5 & 1;
            let select = self.rom_blocks[quarter as usize];
            // Sem o bit 7, esta região fica presa ao bloco de mesmo número.
            let block = if select & 0x80 != 0 { u32::from(select & 7) } else { quarter };
            block << 20 | (bank & 0x1f) << 15 | offset & 0x7fff
        } else {
            return None;
        };
        Some(index as usize)
    }

    fn snes_bwram_index(&self, addr: u32) -> Option<usize> {
        let (bank, offset) = (addr >> 16, addr as usize & 0xffff);
        if bank & 0xf0 == 0x40 {
            Some((bank as usize & 0xf) << 16 | offset)
        } else if bank & 0x40 == 0 && offset & 0xe000 == 0x6000 {
            Some(usize::from(self.snes_bwram_block & 0x1f) << 13 | offset & 0x1fff)
        } else {
            None
        }
    }

    /// Vetores de NMI e IRQ da CPU principal, quando `$2209` os substitui.
    fn swapped_vector(&self, addr: u32) -> Option<u8> {
        let (vector, enable) = match addr {
            0xffea | 0xffeb => (self.snes_vectors[0], 0x10),
            0xffee | 0xffef => (self.snes_vectors[1], 0x40),
            _ => return None,
        };
        (self.snes_control & enable != 0).then(|| vector.to_le_bytes()[addr as usize & 1])
    }

    fn write_bwram(&mut self, index: usize, value: u8, bwram: &mut [u8]) {
        let index = index & (bwram.len() - 1);
        let is_protected = index < 0x100 << (self.protected_size & 0x0f);
        if !is_protected || self.write_enable.contains(&true) {
            bwram[index] = value;
        }
    }

    // --- Registradores ----------------------------------------------------

    fn write_snes(&mut self, reg: u32, value: u8, memory: Memory) {
        match reg {
            0x2200 => {
                if self.control & 0x20 != 0 && value & 0x20 == 0 {
                    self.starting = true;
                }
                self.control = value;
                self.message_to_sa1 = value & 0x0f;
                self.sa1_flags |= value & (irq::OTHER_CPU | irq::NMI);
            }
            0x2201 => self.snes_enable = value & (irq::OTHER_CPU | irq::DMA),
            0x2202 => self.snes_flags &= !value,
            0x2203..=0x2208 => {
                let vector = &mut self.sa1_vectors[(reg - 0x2203) as usize / 2];
                set_byte16(vector, (reg - 0x2203) as u16 & 1, value);
            }
            0x2220..=0x2223 => self.rom_blocks[(reg & 3) as usize] = value,
            0x2224 => self.snes_bwram_block = value,
            0x2226 => self.write_enable[0] = value & 0x80 != 0,
            0x2228 => self.protected_size = value,
            0x2231..=0x2237 => self.write_dma(reg, value, memory),
            _ => {}
        }
    }

    fn write_sa1(&mut self, reg: u32, value: u8, memory: Memory) {
        match reg {
            0x2209 => {
                self.snes_control = value;
                self.message_to_snes = value & 0x0f;
                self.snes_flags |= value & irq::OTHER_CPU;
            }
            0x220a => self.sa1_enable = value & 0xf0,
            0x220b => self.sa1_flags &= !value,
            0x220c..=0x220f => {
                let vector = &mut self.snes_vectors[(reg - 0x220c) as usize / 2];
                set_byte16(vector, reg as u16 & 1, value);
            }
            0x2210 => self.timer_control = value,
            0x2211 => (self.timer_h, self.timer_v) = (0, 0),
            0x2212 | 0x2213 => set_byte16(&mut self.h_compare, reg as u16 & 1, value),
            0x2214 | 0x2215 => set_byte16(&mut self.v_compare, reg as u16 & 1, value),
            0x2225 => self.sa1_bwram_block = value,
            0x2227 => self.write_enable[1] = value & 0x80 != 0,
            0x2230..=0x2239 => self.write_dma(reg, value, memory),
            0x223f => self.bitmap_2bpp = value & 0x80 != 0,
            0x2240..=0x224f => {
                self.bitmap_file[(reg & 0xf) as usize] = value;
                // A cada 8 pixels escritos, converte uma linha de tile.
                if reg & 7 == 7 && self.dma_control & 0xb0 == 0xa0 {
                    self.convert_bitmap_line();
                }
            }
            0x2250 => {
                self.math_control = value;
                if value & 2 != 0 {
                    self.math_result = 0;
                }
            }
            0x2251 | 0x2252 => set_byte16(&mut self.math_a, reg as u16 - 0x2251, value),
            0x2253 => set_byte16(&mut self.math_b, 0, value),
            0x2254 => {
                set_byte16(&mut self.math_b, 1, value);
                self.calculate();
            }
            0x2258 => {
                self.bits_auto = value & 0x80 != 0;
                self.bits_length = if value & 0x0f == 0 { 16 } else { value & 0x0f };
                if !self.bits_auto {
                    self.advance_bits();
                }
            }
            0x2259..=0x225b => {
                set_byte(&mut self.bits_addr, reg - 0x2259, value);
                if reg == 0x225b {
                    self.bits_offset = 0;
                }
            }
            _ => {}
        }
    }

    fn read_sa1(&mut self, reg: u32, memory: &Memory) -> u8 {
        match reg {
            0x2301 => self.sa1_flags | self.message_to_sa1,
            0x2302 => {
                self.h_latch = self.timer_h >> 2;
                self.v_latch = self.timer_v;
                self.h_latch as u8
            }
            0x2303 => (self.h_latch >> 8) as u8,
            0x2304 => self.v_latch as u8,
            0x2305 => (self.v_latch >> 8) as u8,
            0x2306..=0x230a => (self.math_result >> ((reg - 0x2306) * 8)) as u8,
            0x230b => u8::from(self.math_overflow) << 7,
            0x230c => self.bit_window(memory) as u8,
            0x230d => {
                let value = (self.bit_window(memory) >> 8) as u8;
                if self.bits_auto {
                    self.advance_bits();
                }
                value
            }
            _ => 0,
        }
    }

    // --- Timers -----------------------------------------------------------

    /// Avança `clocks` master clocks, sempre pares.
    fn tick(&mut self, clocks: u32) {
        for _ in 0..clocks / 2 {
            let linear = self.timer_control & 0x80 != 0;
            self.timer_h += 2;
            if linear {
                // Um contador só, de 18 bits.
                self.timer_v = (self.timer_v + (self.timer_h >> 11)) & 0x1ff;
                self.timer_h &= 0x7ff;
            } else if self.timer_h >= 1364 {
                self.timer_h = 0;
                self.timer_v += 1;
                if self.timer_v >= self.lines {
                    self.timer_v = 0;
                }
            }
            let at_h = self.timer_h == (self.h_compare & 0x1ff) << 2;
            let at_v = self.timer_v == self.v_compare & 0x1ff;
            let fires = match self.timer_control & 3 {
                0 => false,
                1 => at_h,
                2 => at_v && self.timer_h == 0,
                _ => at_h && at_v,
            };
            if fires {
                self.sa1_flags |= irq::TIMER;
            }
        }
    }

    // --- Aritmética e bits de tamanho variável ----------------------------

    fn calculate(&mut self) {
        const MASK: u64 = (1 << 40) - 1;
        let (a, b) = (i32::from(self.math_a as i16), self.math_b);
        let product = a * i32::from(b as i16);
        if self.math_control & 2 != 0 {
            let sum = self.math_result + (i64::from(product) as u64 & MASK);
            self.math_overflow = sum > MASK;
            self.math_result = sum & MASK;
        } else if self.math_control & 1 == 0 {
            self.math_result = u64::from(product as u32);
        } else {
            // Dividendo com sinal, divisor sem; o resto nunca é negativo.
            self.math_result = if b == 0 {
                0
            } else {
                let divisor = i32::from(b);
                let quotient = a.div_euclid(divisor) as u16;
                let remainder = a.rem_euclid(divisor) as u16;
                u64::from(remainder) << 16 | u64::from(quotient)
            };
            self.math_a = 0;
        }
        self.math_b = 0;
    }

    fn bit_window(&self, memory: &Memory) -> u16 {
        let bytes = [0, 1, 2].map(|i| self.read_memory(self.bits_addr.wrapping_add(i), memory));
        let word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]);
        (word >> self.bits_offset) as u16
    }

    fn advance_bits(&mut self) {
        let offset = self.bits_offset + self.bits_length;
        self.bits_addr = self.bits_addr.wrapping_add(u32::from(offset >> 3)) & 0xff_ffff;
        self.bits_offset = offset & 7;
    }

    // --- DMA --------------------------------------------------------------

    fn write_dma(&mut self, reg: u32, value: u8, memory: Memory) {
        match reg {
            0x2230 => {
                self.dma_control = value;
                if value & 0x80 == 0 {
                    self.convert_line = 0;
                }
            }
            0x2231 => {
                self.convert_mode = value;
                if value & 0x80 != 0 {
                    self.converting = false;
                }
            }
            0x2232..=0x2234 => set_byte(&mut self.dma_source, reg - 0x2232, value),
            0x2235..=0x2237 => set_byte(&mut self.dma_dest, reg - 0x2235, value),
            0x2238 | 0x2239 => set_byte16(&mut self.dma_count, reg as u16 & 1, value),
            _ => {}
        }
        // A escrita do destino dispara: byte do meio para a I-RAM, alto para a
        // BW-RAM.
        let enabled = self.dma_control & 0x80 != 0;
        let converts = self.dma_control & 0x20 != 0;
        let to_bwram = self.dma_control & 0x04 != 0;
        match reg {
            0x2236 if enabled && converts && self.dma_control & 0x10 != 0 => {
                self.converting = true;
                self.snes_flags |= irq::DMA;
            }
            0x2236 if enabled && !converts && !to_bwram => self.run_dma(memory),
            0x2237 if enabled && !converts && to_bwram => self.run_dma(memory),
            _ => {}
        }
    }

    fn run_dma(&mut self, memory: Memory) {
        let to_bwram = self.dma_control & 0x04 != 0;
        let source_kind = self.dma_control & 3;
        for i in 0..u32::from(self.dma_count) {
            let source = self.dma_source.wrapping_add(i);
            let value = match source_kind {
                0 => self
                    .rom_index(source & 0xff_ffff)
                    .map_or(0, |index| memory.rom[index & (memory.rom.len() - 1)]),
                1 => memory.bwram[source as usize & (memory.bwram.len() - 1)],
                _ => self.iram[source as usize & (IRAM_SIZE - 1)],
            };
            let dest = self.dma_dest.wrapping_add(i) as usize;
            if to_bwram {
                let index = dest & (memory.bwram.len() - 1);
                memory.bwram[index] = value;
            } else {
                self.iram[dest & (IRAM_SIZE - 1)] = value;
            }
        }
        let per_byte = if to_bwram || source_kind == 1 { 4 } else { 2 };
        let clocks = u32::from(self.dma_count) * per_byte;
        self.clock += u64::from(clocks);
        self.tick(clocks);
        self.sa1_flags |= irq::DMA;
    }

    /// Bits por pixel da conversão: 8, 4 ou 2.
    fn convert_depth(&self) -> usize {
        8 >> (self.convert_mode & 3).min(2)
    }

    /// Conversão tipo 1: a CPU principal faz um DMA da BW-RAM e recebe tiles no
    /// lugar do bitmap. Cada tile é montado na I-RAM quando ela pede o primeiro
    /// byte dele.
    fn converted_byte(&mut self, addr: u32, bwram: &[u8]) -> u8 {
        let depth = self.convert_depth();
        let tile_size = depth * 8;
        let within = addr as usize & (tile_size - 1);
        let mask = bwram.len() - 1;
        if within == 0 {
            let width_shift = (self.convert_mode >> 2 & 7).min(5);
            let line_size = depth << width_shift;
            let source = self.dma_source as usize;
            let tile = ((addr as usize).wrapping_sub(source) & mask) / tile_size;
            let (row, column) = (tile >> width_shift, tile & ((1 << width_shift) - 1));
            for y in 0..8 {
                let start = source + (row * 8 + y) * line_size + column * depth;
                let mut pixels = [0; 8];
                for (x, pixel) in pixels.iter_mut().enumerate() {
                    let bit = x * depth;
                    let byte = bwram[(start + bit / 8) & mask];
                    *pixel = byte >> (bit % 8);
                }
                self.store_planes(self.dma_dest as usize + y * 2, &pixels, depth);
            }
        }
        self.iram[(self.dma_dest as usize + within) & (IRAM_SIZE - 1)]
    }

    /// Conversão tipo 2: o SA-1 escreve 8 pixels por vez em `$2240`, alternando
    /// entre dois tiles de destino.
    fn convert_bitmap_line(&mut self) {
        let depth = self.convert_depth();
        let line = usize::from(self.convert_line);
        let tiles = self.dma_dest as usize & !(depth * 16 - 1);
        let mut pixels = [0; 8];
        pixels.copy_from_slice(&self.bitmap_file[(line & 1) * 8..][..8]);
        self.store_planes(tiles + (line & 8) * depth + (line & 7) * 2, &pixels, depth);
        self.convert_line = (self.convert_line + 1) & 15;
    }

    /// Grava na I-RAM uma linha de tile, em planos de bits.
    fn store_planes(&mut self, base: usize, pixels: &[u8; 8], depth: usize) {
        for plane in 0..depth {
            let byte = pixels.iter().fold(0, |byte, pixel| byte << 1 | pixel >> plane & 1);
            self.iram[(base + (plane >> 1) * 16 + (plane & 1)) & (IRAM_SIZE - 1)] = byte;
        }
    }

    // --- Memória vista pelo SA-1 ------------------------------------------

    /// ROM, I-RAM e BW-RAM, sem registradores.
    fn read_memory(&self, addr: u32, memory: &Memory) -> u8 {
        let addr = addr & 0xff_ffff;
        if let Some(index) = self.rom_index(addr) {
            return memory.rom[index & (memory.rom.len() - 1)];
        }
        match self.sa1_location(addr) {
            Location::Iram(index) => self.iram[index],
            Location::Bwram(index) => memory.bwram[index & (memory.bwram.len() - 1)],
            Location::Bitmap(index) => {
                let (byte, shift, mask) = self.bitmap_position(index);
                memory.bwram[byte & (memory.bwram.len() - 1)] >> shift & mask
            }
            Location::None => 0,
        }
    }

    fn write_memory(&mut self, addr: u32, value: u8, memory: &mut Memory) {
        match self.sa1_location(addr) {
            Location::Iram(index) => self.iram[index] = value,
            Location::Bwram(index) => self.write_bwram(index, value, memory.bwram),
            Location::Bitmap(index) => {
                let (byte, shift, mask) = self.bitmap_position(index);
                let old = memory.bwram[byte & (memory.bwram.len() - 1)];
                let merged = old & !(mask << shift) | (value & mask) << shift;
                self.write_bwram(byte, merged, memory.bwram);
            }
            Location::None => {}
        }
    }

    fn sa1_location(&self, addr: u32) -> Location {
        let (bank, offset) = (addr >> 16, addr as usize & 0xffff);
        match bank {
            0x40..=0x4f => Location::Bwram((bank as usize & 0xf) << 16 | offset),
            0x60..=0x6f => Location::Bitmap((bank as usize & 0xf) << 16 | offset),
            _ if bank & 0x40 != 0 => Location::None,
            _ => match offset {
                0x0000..=0x07ff | 0x3000..=0x37ff => Location::Iram(offset & 0x7ff),
                0x6000..=0x7fff => {
                    let block = usize::from(self.sa1_bwram_block);
                    if block & 0x80 != 0 {
                        Location::Bitmap((block & 0x7f) << 13 | offset & 0x1fff)
                    } else {
                        Location::Bwram((block & 0x1f) << 13 | offset & 0x1fff)
                    }
                }
                _ => Location::None,
            },
        }
    }

    /// Byte, deslocamento e máscara de um pixel da área de bitmap.
    fn bitmap_position(&self, index: usize) -> (usize, usize, u8) {
        if self.bitmap_2bpp {
            (index >> 2, (index & 3) * 2, 0x03)
        } else {
            (index >> 1, (index & 1) * 4, 0x0f)
        }
    }
}

/// Onde cai um endereço do SA-1 fora da ROM.
enum Location {
    Iram(usize),
    Bwram(usize),
    /// Um pixel por endereço.
    Bitmap(usize),
    None,
}

struct Sa1Bus<'a> {
    regs: &'a mut Registers,
    memory: Memory<'a>,
}

impl Sa1Bus<'_> {
    fn spend(&mut self, addr: u32) {
        // A BW-RAM tem metade da velocidade da ROM e da I-RAM.
        let is_bwram =
            matches!(self.regs.sa1_location(addr), Location::Bwram(_) | Location::Bitmap(_))
                && self.regs.rom_index(addr).is_none();
        self.advance(if is_bwram { 4 } else { 2 });
    }

    fn advance(&mut self, clocks: u32) {
        self.regs.clock += u64::from(clocks);
        self.regs.tick(clocks);
    }
}

impl Bus for Sa1Bus<'_> {
    fn read(&mut self, addr: u32) -> u8 {
        self.spend(addr);
        // Os vetores vêm de registradores, não da ROM.
        let vector = match addr & !1 {
            0xfffc => Some(self.regs.sa1_vectors[0]),
            0xffea | 0xfffa => Some(self.regs.sa1_vectors[1]),
            0xffee | 0xfffe => Some(self.regs.sa1_vectors[2]),
            _ => None,
        };
        if let Some(vector) = vector {
            return vector.to_le_bytes()[addr as usize & 1];
        }
        if addr & 0x40_fe00 == 0x2200 {
            return self.regs.read_sa1(addr & 0xffff, &self.memory);
        }
        self.regs.read_memory(addr, &self.memory)
    }

    fn write(&mut self, addr: u32, value: u8) {
        self.spend(addr);
        if addr & 0x40_fe00 == 0x2200 {
            let memory = Memory { rom: self.memory.rom, bwram: self.memory.bwram };
            return self.regs.write_sa1(addr & 0xffff, value, memory);
        }
        self.regs.write_memory(addr, value, &mut self.memory);
    }

    fn idle(&mut self) {
        self.advance(2);
    }

    fn nmi_line(&self) -> bool {
        self.regs.sa1_flags & self.regs.sa1_enable & irq::NMI != 0
    }

    fn irq_line(&self) -> bool {
        self.regs.sa1_flags & self.regs.sa1_enable & !irq::NMI != 0
    }
}

state!(Sa1 { cpu, regs });
state!(Registers {
    iram,
    clock,
    control,
    starting,
    message_to_sa1,
    message_to_snes,
    sa1_flags,
    sa1_enable,
    snes_flags,
    snes_enable,
    sa1_vectors,
    snes_control,
    snes_vectors,
    rom_blocks,
    snes_bwram_block,
    sa1_bwram_block,
    write_enable,
    protected_size,
    bitmap_2bpp,
    timer_control,
    timer_h,
    timer_v,
    h_compare,
    v_compare,
    h_latch,
    v_latch,
    lines,
    dma_control,
    convert_mode,
    dma_source,
    dma_dest,
    dma_count,
    converting,
    bitmap_file,
    convert_line,
    math_control,
    math_a,
    math_b,
    math_result,
    math_overflow,
    bits_auto,
    bits_length,
    bits_addr,
    bits_offset
});
