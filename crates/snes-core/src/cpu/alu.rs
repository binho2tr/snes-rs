//! Aritmética, lógica e deslocamentos. `eight` indica operação de 8 bits.

use super::{Cpu, flag};

#[inline(always)]
fn mask(eight: bool) -> u16 {
    if eight { 0xff } else { 0xffff }
}

#[inline(always)]
fn sign(eight: bool) -> u16 {
    if eight { 0x80 } else { 0x8000 }
}

impl Cpu {
    #[inline(always)]
    fn carry(&self) -> u16 {
        u16::from(self.p & flag::C)
    }

    #[inline(always)]
    pub(super) fn lda(&mut self, value: u16) {
        self.set_a(value);
        self.set_nz(value, self.m8());
    }

    pub(super) fn ora(&mut self, value: u16) {
        self.lda(self.a | value);
    }

    pub(super) fn and(&mut self, value: u16) {
        self.lda(self.a & value);
    }

    pub(super) fn eor(&mut self, value: u16) {
        self.lda(self.a ^ value);
    }

    pub(super) fn adc(&mut self, value: u16) {
        self.add(value, false);
    }

    /// Subtração é soma do complemento; só o ajuste decimal difere.
    pub(super) fn sbc(&mut self, value: u16) {
        self.add(!value, true);
    }

    fn add(&mut self, value: u16, subtract: bool) {
        let eight = self.m8();
        let (mask, sign) = (u32::from(mask(eight)), u32::from(sign(eight)));
        let a = u32::from(self.a) & mask;
        let b = u32::from(value) & mask;
        let carry = u32::from(self.carry());

        let (result, carry_out, overflow_from) = if self.p & flag::D == 0 {
            let sum = a + b + carry;
            (sum, sum > mask, sum)
        } else {
            decimal_add(a, b, carry, if eight { 2 } else { 4 }, subtract)
        };
        self.set_flag(flag::V, !(a ^ b) & (a ^ overflow_from) & sign != 0);
        self.set_flag(flag::C, carry_out);
        self.lda((result & mask) as u16);
    }

    pub(super) fn compare(&mut self, register: u16, value: u16, eight: bool) {
        let register = register & mask(eight);
        let value = value & mask(eight);
        self.set_flag(flag::C, register >= value);
        self.set_nz(register.wrapping_sub(value), eight);
    }

    pub(super) fn bit(&mut self, value: u16) {
        let eight = self.m8();
        self.bit_imm(value);
        self.set_flag(flag::N, value & sign(eight) != 0);
        self.set_flag(flag::V, value & (sign(eight) >> 1) != 0);
    }

    /// `BIT #imm` só altera Z.
    pub(super) fn bit_imm(&mut self, value: u16) {
        self.set_flag(flag::Z, self.a & value & mask(self.m8()) == 0);
    }

    // --- Read-modify-write ------------------------------------------------

    pub(super) fn asl(&mut self, value: u16, eight: bool) -> u16 {
        self.set_flag(flag::C, value & sign(eight) != 0);
        self.rmw_result(value << 1, eight)
    }

    pub(super) fn rol(&mut self, value: u16, eight: bool) -> u16 {
        let carry = self.carry();
        self.set_flag(flag::C, value & sign(eight) != 0);
        self.rmw_result(value << 1 | carry, eight)
    }

    pub(super) fn lsr(&mut self, value: u16, eight: bool) -> u16 {
        self.set_flag(flag::C, value & 1 != 0);
        self.rmw_result((value & mask(eight)) >> 1, eight)
    }

    pub(super) fn ror(&mut self, value: u16, eight: bool) -> u16 {
        let high = if self.carry() != 0 { sign(eight) } else { 0 };
        self.set_flag(flag::C, value & 1 != 0);
        self.rmw_result((value & mask(eight)) >> 1 | high, eight)
    }

    pub(super) fn inc(&mut self, value: u16, eight: bool) -> u16 {
        self.rmw_result(value.wrapping_add(1), eight)
    }

    pub(super) fn dec(&mut self, value: u16, eight: bool) -> u16 {
        self.rmw_result(value.wrapping_sub(1), eight)
    }

    pub(super) fn tsb(&mut self, value: u16, _eight: bool) -> u16 {
        self.bit_imm(value);
        value | self.a
    }

    pub(super) fn trb(&mut self, value: u16, _eight: bool) -> u16 {
        self.bit_imm(value);
        value & !self.a
    }

    #[inline(always)]
    fn rmw_result(&mut self, value: u16, eight: bool) -> u16 {
        self.set_nz(value, eight);
        value & mask(eight)
    }
}

/// Soma BCD dígito a dígito. Devolve o resultado, o carry e o valor do qual o
/// hardware deriva V: a soma antes da correção do dígito mais alto.
fn decimal_add(a: u32, b: u32, carry: u32, digits: u32, subtract: bool) -> (u32, bool, u32) {
    let mut carry = carry;
    let mut result = 0;
    let mut before_fix = 0;
    for digit in 0..digits {
        let shift = digit * 4;
        let sum = (a >> shift & 0xf) + (b >> shift & 0xf) + carry;
        before_fix = result | sum << shift;
        let fixed = if subtract {
            // `b` já vem complementado: sem carry, houve empréstimo.
            carry = u32::from(sum > 0xf);
            if carry == 0 { sum.wrapping_sub(6) } else { sum }
        } else {
            let fixed = if sum > 9 { sum + 6 } else { sum };
            carry = u32::from(fixed > 0xf);
            fixed
        };
        result |= (fixed & 0xf) << shift;
    }
    (result, carry != 0, before_fix)
}
