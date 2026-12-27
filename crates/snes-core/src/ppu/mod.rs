//! PPU: registradores, memórias e, em `render`, o desenho da tela.

use crate::state::state;
mod render;

use alloc::boxed::Box;
use alloc::vec;

use render::Line;
pub use render::{MAX_HEIGHT, WIDTH, to_rgb};

/// Posição do feixe e situação da tela no momento do acesso.
#[derive(Clone, Copy)]
pub(crate) struct Beam {
    pub dot: u16,
    pub line: u16,
    pub vblank: bool,
    pub field: bool,
    pub pal: bool,
}

#[derive(Clone)]
pub struct Ppu {
    /// Último valor escrito em `$2100-$213F`.
    pub regs: [u8; 0x40],
    pub vram: Box<[u8; 0x1_0000]>,
    pub cgram: [u8; 0x200],
    pub oam: [u8; 0x220],
    pub bg_hofs: [u16; 4],
    pub bg_vofs: [u16; 4],
    /// `$211B-$2120` (A, B, C, D, X, Y).
    pub m7: [u16; 6],
    pub m7_hofs: u16,
    pub m7_vofs: u16,

    vram_addr: u16,
    vram_latch: [u8; 2],
    cgram_addr: u16,
    cgram_latch: u8,
    oam_addr: u16,
    oam_reload: u16,
    oam_latch: u8,
    ofs_latch1: u8,
    ofs_latch2: u8,
    m7_latch: u8,
    h_latch: u16,
    v_latch: u16,
    h_second: bool,
    v_second: bool,
    counters_latched: bool,
    mdr1: u8,
    mdr2: u8,

    /// `$2132`, montada em BGR de 15 bits.
    fixed_color: u16,
    /// Bits de excesso de sprites em `$213E`.
    obj_overflow: u8,
    line: Line,
    output: Box<[u16]>,
}

impl Default for Ppu {
    fn default() -> Self {
        let mut regs = [0; 0x40];
        regs[0x00] = 0x80; // A tela liga apagada
        Self {
            regs,
            vram: Box::new([0; 0x1_0000]),
            cgram: [0; 0x200],
            oam: [0; 0x220],
            bg_hofs: [0; 4],
            bg_vofs: [0; 4],
            m7: [0; 6],
            m7_hofs: 0,
            m7_vofs: 0,
            vram_addr: 0,
            vram_latch: [0; 2],
            cgram_addr: 0,
            cgram_latch: 0,
            oam_addr: 0,
            oam_reload: 0,
            oam_latch: 0,
            ofs_latch1: 0,
            ofs_latch2: 0,
            m7_latch: 0,
            h_latch: 0,
            v_latch: 0,
            h_second: false,
            v_second: false,
            counters_latched: false,
            mdr1: 0,
            mdr2: 0,
            fixed_color: 0,
            obj_overflow: 0,
            line: Line::new(),
            output: vec![0; WIDTH * MAX_HEIGHT].into_boxed_slice(),
        }
    }
}

impl Ppu {
    pub fn forced_blank(&self) -> bool {
        self.regs[0x00] & 0x80 != 0
    }

    pub fn brightness(&self) -> u8 {
        self.regs[0x00] & 0x0f
    }

    pub fn interlace(&self) -> bool {
        self.regs[0x33] & 0x01 != 0
    }

    /// Primeira linha do vblank.
    pub fn vblank_line(&self) -> u16 {
        if self.regs[0x33] & 0x04 != 0 { 240 } else { 225 }
    }

    /// Cor em BGR de 15 bits.
    pub fn color(&self, index: u8) -> u16 {
        let i = usize::from(index) * 2;
        u16::from_le_bytes([self.cgram[i], self.cgram[i + 1]])
    }

    pub(crate) fn enter_vblank(&mut self) {
        if !self.forced_blank() {
            self.oam_addr = self.oam_reload;
        }
    }

    pub(crate) fn latch_counters(&mut self, beam: Beam) {
        self.h_latch = beam.dot;
        self.v_latch = beam.line;
        self.counters_latched = true;
    }

    /// VRAM e OAM só aceitam acesso com a PPU parada.
    fn memory_free(&self, beam: Beam) -> bool {
        beam.vblank || self.forced_blank()
    }

    pub(crate) fn write(&mut self, reg: u32, value: u8, beam: Beam) {
        let reg = reg as usize & 0x3f;
        self.regs[reg] = value;
        match reg {
            0x02 | 0x03 => {
                self.oam_reload = u16::from_le_bytes([self.regs[0x02], self.regs[0x03] & 1]) << 1;
                self.oam_addr = self.oam_reload;
            }
            0x04 => self.write_oam(value, beam),
            0x0d..=0x14 => self.write_offset(reg, value),
            0x16 | 0x17 => {
                self.vram_addr = u16::from_le_bytes([self.regs[0x16], self.regs[0x17]]);
                self.fill_vram_latch(beam);
            }
            0x18 | 0x19 => {
                let high = reg & 1;
                if self.memory_free(beam) {
                    self.vram[self.vram_index() | high] = value;
                }
                self.advance_vram(high);
            }
            0x1b..=0x20 => self.m7[reg - 0x1b] = self.m7_word(value),
            0x21 => self.cgram_addr = u16::from(value) << 1,
            0x22 => {
                if self.cgram_addr & 1 == 0 {
                    self.cgram_latch = value;
                } else {
                    let index = usize::from(self.cgram_addr & 0x1fe);
                    self.cgram[index] = self.cgram_latch;
                    self.cgram[index + 1] = value & 0x7f;
                }
                self.cgram_addr = (self.cgram_addr + 1) & 0x1ff;
            }
            0x32 => {
                let level = u16::from(value & 0x1f);
                for (bit, shift) in [(0x20, 0), (0x40, 5), (0x80, 10)] {
                    if value & bit != 0 {
                        self.fixed_color = self.fixed_color & !(0x1f << shift) | level << shift;
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn read(&mut self, reg: u32, cpu_mdr: u8, beam: Beam) -> u8 {
        let reg = reg as usize & 0x3f;
        match reg {
            0x34..=0x36 => {
                self.mdr1 = (self.multiply() >> ((reg - 0x34) * 8)) as u8;
                self.mdr1
            }
            0x38 => {
                self.mdr1 = self.oam[self.oam_index()];
                self.oam_addr = (self.oam_addr + 1) & 0x3ff;
                self.mdr1
            }
            0x39 | 0x3a => {
                let high = reg - 0x39;
                self.mdr1 = self.vram_latch[high];
                // O latch recarrega antes de o endereço avançar.
                if self.increments_on(high) {
                    self.fill_vram_latch(beam);
                }
                self.advance_vram(high);
                self.mdr1
            }
            0x3b => {
                let value = self.cgram[usize::from(self.cgram_addr)];
                let open = if self.cgram_addr & 1 != 0 { self.mdr2 & 0x80 } else { 0 };
                self.cgram_addr = (self.cgram_addr + 1) & 0x1ff;
                self.mdr2 = value | open;
                self.mdr2
            }
            0x3c => {
                self.mdr2 = counter_byte(self.h_latch, &mut self.h_second, self.mdr2);
                self.mdr2
            }
            0x3d => {
                self.mdr2 = counter_byte(self.v_latch, &mut self.v_second, self.mdr2);
                self.mdr2
            }
            0x3e => {
                self.mdr1 = self.obj_overflow | self.mdr1 & 0x10 | 0x01;
                self.mdr1
            }
            0x3f => {
                self.mdr2 = u8::from(beam.field) << 7
                    | u8::from(self.counters_latched) << 6
                    | self.mdr2 & 0x20
                    | u8::from(beam.pal) << 4
                    | 0x03;
                self.counters_latched = false;
                self.h_second = false;
                self.v_second = false;
                self.mdr2
            }
            // Registradores só de escrita que devolvem o barramento da PPU1.
            0x04..=0x06 | 0x08..=0x0a | 0x14..=0x16 | 0x18..=0x1a | 0x24..=0x26 | 0x28..=0x2a => {
                self.mdr1
            }
            _ => cpu_mdr,
        }
    }

    /// `$2134-$2136`: M7A (16 bits) vezes o byte alto de M7B, com sinal.
    fn multiply(&self) -> i32 {
        i32::from(self.m7[0] as i16) * i32::from((self.m7[1] >> 8) as i8)
    }

    fn m7_word(&mut self, value: u8) -> u16 {
        let word = u16::from_le_bytes([self.m7_latch, value]);
        self.m7_latch = value;
        word
    }

    fn write_offset(&mut self, reg: usize, value: u8) {
        if reg == 0x0d {
            self.m7_hofs = self.m7_word(value);
        } else if reg == 0x0e {
            self.m7_vofs = self.m7_word(value);
        }
        let bg = (reg - 0x0d) / 2;
        if reg & 1 != 0 {
            let low = self.ofs_latch1 & !7 | self.ofs_latch2 & 7;
            self.bg_hofs[bg] = u16::from_le_bytes([low, value]) & 0x3ff;
            self.ofs_latch2 = value;
        } else {
            self.bg_vofs[bg] = u16::from_le_bytes([self.ofs_latch1, value]) & 0x3ff;
        }
        self.ofs_latch1 = value;
    }

    // --- OAM --------------------------------------------------------------

    fn oam_index(&self) -> usize {
        // A tabela alta (32 bytes) se repete em $200-$3FF.
        let addr = usize::from(self.oam_addr);
        if addr < 0x200 { addr } else { 0x200 | addr & 0x1f }
    }

    fn write_oam(&mut self, value: u8, beam: Beam) {
        let index = self.oam_index();
        let free = self.memory_free(beam);
        if self.oam_addr & 1 == 0 {
            self.oam_latch = value;
        }
        if index >= 0x200 {
            if free {
                self.oam[index] = value;
            }
        } else if index & 1 != 0 && free {
            // A tabela baixa é escrita em pares.
            self.oam[index - 1] = self.oam_latch;
            self.oam[index] = value;
        }
        self.oam_addr = (self.oam_addr + 1) & 0x3ff;
    }

    // --- VRAM -------------------------------------------------------------

    /// Endereço em bytes, já com a rotação de `$2115`.
    fn vram_index(&self) -> usize {
        let a = self.vram_addr;
        let word = match self.regs[0x15] >> 2 & 3 {
            0 => a,
            1 => a & 0xff00 | (a & 0x001f) << 3 | a >> 5 & 7,
            2 => a & 0xfe00 | (a & 0x003f) << 3 | a >> 6 & 7,
            _ => a & 0xfc00 | (a & 0x007f) << 3 | a >> 7 & 7,
        };
        usize::from(word & 0x7fff) << 1
    }

    fn fill_vram_latch(&mut self, beam: Beam) {
        if self.memory_free(beam) {
            let index = self.vram_index();
            self.vram_latch = [self.vram[index], self.vram[index + 1]];
        }
    }

    fn increments_on(&self, high: usize) -> bool {
        usize::from(self.regs[0x15] >> 7) == high
    }

    fn advance_vram(&mut self, high: usize) {
        if self.increments_on(high) {
            let step = [1, 32, 128, 128][usize::from(self.regs[0x15] & 3)];
            self.vram_addr = self.vram_addr.wrapping_add(step);
        }
    }
}

/// `$213C/$213D`: byte baixo e, na segunda leitura, o bit 8.
fn counter_byte(counter: u16, second: &mut bool, mdr: u8) -> u8 {
    let value = if *second { mdr & 0xfe | (counter >> 8) as u8 & 1 } else { counter as u8 };
    *second = !*second;
    value
}

state!(Ppu {
    regs,
    vram,
    cgram,
    oam,
    bg_hofs,
    bg_vofs,
    m7,
    m7_hofs,
    m7_vofs,
    vram_addr,
    vram_latch,
    cgram_addr,
    cgram_latch,
    oam_addr,
    oam_reload,
    oam_latch,
    ofs_latch1,
    ofs_latch2,
    m7_latch,
    h_latch,
    v_latch,
    h_second,
    v_second,
    counters_latched,
    mdr1,
    mdr2,
    fixed_color,
    obj_overflow,
    line,
    output
});
