//! Registradores internos da CPU do SNES: multiplicação, divisão e controles.

/// Multiplicador e divisor de `$4202-$4206`. Os dois avançam um bit por ciclo
/// da CPU, então ler o resultado cedo demais devolve um valor parcial.
use crate::state::state;
#[derive(Clone, Default)]
pub(crate) struct MulDiv {
    factor: u8,
    dividend: u16,
    /// `$4214`
    pub quotient: u16,
    /// `$4216`
    pub product: u16,
    shift: u32,
    mul_steps: u8,
    div_steps: u8,
}

impl MulDiv {
    pub fn new() -> Self {
        Self { factor: 0xff, dividend: 0xffff, ..Self::default() }
    }

    pub fn write(&mut self, reg: u32, value: u8) {
        let busy = self.mul_steps != 0 || self.div_steps != 0;
        match reg {
            0x4202 => self.factor = value,
            0x4203 => {
                self.product = 0;
                if !busy {
                    self.quotient = u16::from_le_bytes([self.factor, value]);
                    self.shift = u32::from(value);
                    self.mul_steps = 8;
                }
            }
            0x4204 => self.dividend = self.dividend & 0xff00 | u16::from(value),
            0x4205 => self.dividend = self.dividend & 0x00ff | u16::from(value) << 8,
            _ => {
                self.product = self.dividend;
                if !busy {
                    self.shift = u32::from(value) << 16;
                    self.div_steps = 16;
                }
            }
        }
    }

    #[inline(always)]
    pub fn cycle(&mut self) {
        if self.mul_steps != 0 {
            self.mul_steps -= 1;
            if self.quotient & 1 != 0 {
                self.product = self.product.wrapping_add(self.shift as u16);
            }
            self.quotient >>= 1;
            self.shift <<= 1;
        } else if self.div_steps != 0 {
            self.div_steps -= 1;
            self.quotient <<= 1;
            self.shift >>= 1;
            if u32::from(self.product) >= self.shift {
                self.product -= self.shift as u16;
                self.quotient |= 1;
            }
        }
    }
}

/// Botões, na ordem em que o controle os envia (B primeiro, no bit 15).
pub mod button {
    pub const B: u16 = 0x8000;
    pub const Y: u16 = 0x4000;
    pub const SELECT: u16 = 0x2000;
    pub const START: u16 = 0x1000;
    pub const UP: u16 = 0x0800;
    pub const DOWN: u16 = 0x0400;
    pub const LEFT: u16 = 0x0200;
    pub const RIGHT: u16 = 0x0100;
    pub const A: u16 = 0x0080;
    pub const X: u16 = 0x0040;
    pub const L: u16 = 0x0020;
    pub const R: u16 = 0x0010;
}

#[derive(Clone, Default)]
pub(crate) struct Pads {
    pub held: [u16; 2],
    /// Resultado da leitura automática (`$4218-$421B`).
    pub auto: [u16; 2],
    shift: [u16; 2],
    strobe: bool,
}

impl Pads {
    pub fn write_strobe(&mut self, value: u8) {
        self.strobe = value & 1 != 0;
        if self.strobe {
            self.shift = self.held;
        }
    }

    pub fn read_serial(&mut self, pad: usize) -> u8 {
        if self.strobe {
            self.shift = self.held;
        }
        let bit = (self.shift[pad] >> 15) as u8;
        // Depois dos 16 bits, o controle padrão devolve 1.
        self.shift[pad] = self.shift[pad] << 1 | 1;
        bit
    }

    pub fn auto_read(&mut self) {
        self.auto = self.held;
        self.shift = [0xffff; 2];
    }
}

state!(MulDiv { factor, dividend, quotient, product, shift, mul_steps, div_steps });
state!(Pads { held, auto, shift, strobe });
