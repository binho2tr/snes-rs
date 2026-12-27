//! CPU SPC700 com precisão de ciclo, no mesmo esquema da CPU principal: cada
//! ciclo é uma chamada a [`SmpBus`].

/// O que o SPC700 enxerga: 64 KB com registradores em `$F0-$FF`.
use crate::state::state;
pub trait SmpBus {
    fn read(&mut self, addr: u16) -> u8;
    fn write(&mut self, addr: u16, value: u8);
    fn idle(&mut self);
}

mod flag {
    pub const C: u8 = 0x01;
    pub const Z: u8 = 0x02;
    pub const I: u8 = 0x04;
    pub const H: u8 = 0x08;
    pub const B: u8 = 0x10;
    /// Página direta em `$0100`.
    pub const P: u8 = 0x20;
    pub const V: u8 = 0x40;
    pub const N: u8 = 0x80;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Smp {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub psw: u8,
    pub pc: u16,
    /// Parado por `SLEEP` ou `STOP`. No SNES não há interrupção que o acorde.
    pub halted: bool,
}

/// Operações de um operando sobre a memória ou um registrador.
type Modify = fn(&mut Smp, u8) -> u8;

impl Smp {
    pub fn step<B: SmpBus>(&mut self, bus: &mut B) {
        if self.halted {
            return self.wait_halted(bus);
        }
        let opcode = self.fetch(bus);
        self.execute(bus, opcode);
    }

    // --- Acessos ----------------------------------------------------------

    fn fetch<B: SmpBus>(&mut self, bus: &mut B) -> u8 {
        let value = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        value
    }

    fn fetch16<B: SmpBus>(&mut self, bus: &mut B) -> u16 {
        let lo = self.fetch(bus);
        u16::from_le_bytes([lo, self.fetch(bus)])
    }

    /// Instruções de um byte leem o seguinte e o descartam.
    fn dummy<B: SmpBus>(&self, bus: &mut B) {
        bus.read(self.pc);
    }

    /// Endereço na página direta.
    fn dp(&self, offset: u8) -> u16 {
        u16::from(offset) | if self.psw & flag::P != 0 { 0x100 } else { 0 }
    }

    /// Ponteiro na página direta, sem sair dela.
    fn dp_word<B: SmpBus>(&self, bus: &mut B, offset: u8) -> u16 {
        let lo = bus.read(self.dp(offset));
        u16::from_le_bytes([lo, bus.read(self.dp(offset.wrapping_add(1)))])
    }

    fn push<B: SmpBus>(&mut self, bus: &mut B, value: u8) {
        bus.write(0x100 | u16::from(self.sp), value);
        self.sp = self.sp.wrapping_sub(1);
    }

    fn push16<B: SmpBus>(&mut self, bus: &mut B, value: u16) {
        self.push(bus, (value >> 8) as u8);
        self.push(bus, value as u8);
    }

    fn pull<B: SmpBus>(&mut self, bus: &mut B) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        bus.read(0x100 | u16::from(self.sp))
    }

    fn pull16<B: SmpBus>(&mut self, bus: &mut B) -> u16 {
        let lo = self.pull(bus);
        u16::from_le_bytes([lo, self.pull(bus)])
    }

    fn wait_halted<B: SmpBus>(&mut self, bus: &mut B) {
        self.dummy(bus);
        bus.idle();
    }

    // --- Flags e aritmética -----------------------------------------------

    fn set(&mut self, mask: u8, on: bool) {
        self.psw = if on { self.psw | mask } else { self.psw & !mask };
    }

    fn carry(&self) -> u8 {
        self.psw & flag::C
    }

    fn nz(&mut self, value: u8) -> u8 {
        self.set(flag::Z, value == 0);
        self.set(flag::N, value & 0x80 != 0);
        value
    }

    fn nz16(&mut self, value: u16) {
        self.set(flag::Z, value == 0);
        self.set(flag::N, value & 0x8000 != 0);
    }

    fn ya(&self) -> u16 {
        u16::from_le_bytes([self.a, self.y])
    }

    fn set_ya(&mut self, value: u16) {
        [self.a, self.y] = value.to_le_bytes();
    }

    fn adc(&mut self, a: u8, b: u8) -> u8 {
        let sum = u16::from(a) + u16::from(b) + u16::from(self.carry());
        let result = sum as u8;
        self.set(flag::C, sum > 0xff);
        self.set(flag::H, (a ^ b ^ result) & 0x10 != 0);
        self.set(flag::V, !(a ^ b) & (a ^ result) & 0x80 != 0);
        self.nz(result)
    }

    fn compare(&mut self, a: u8, b: u8) {
        self.set(flag::C, a >= b);
        self.nz(a.wrapping_sub(b));
    }

    /// OR, AND, EOR, CMP, ADC, SBC e MOV, na ordem dos 3 bits altos do opcode.
    /// CMP devolve `a` intacto.
    fn alu(&mut self, operation: u8, a: u8, b: u8) -> u8 {
        match operation {
            0 => self.nz(a | b),
            1 => self.nz(a & b),
            2 => self.nz(a ^ b),
            3 => {
                self.compare(a, b);
                a
            }
            4 => self.adc(a, b),
            5 => self.adc(a, !b),
            _ => self.nz(b),
        }
    }

    fn asl(&mut self, value: u8) -> u8 {
        self.set(flag::C, value & 0x80 != 0);
        self.nz(value << 1)
    }

    fn rol(&mut self, value: u8) -> u8 {
        let carry = self.carry();
        self.set(flag::C, value & 0x80 != 0);
        self.nz(value << 1 | carry)
    }

    fn lsr(&mut self, value: u8) -> u8 {
        self.set(flag::C, value & 1 != 0);
        self.nz(value >> 1)
    }

    fn ror(&mut self, value: u8) -> u8 {
        let carry = self.carry();
        self.set(flag::C, value & 1 != 0);
        self.nz(value >> 1 | carry << 7)
    }

    fn inc(&mut self, value: u8) -> u8 {
        self.nz(value.wrapping_add(1))
    }

    fn dec(&mut self, value: u8) -> u8 {
        self.nz(value.wrapping_sub(1))
    }

    /// ASL, ROL, LSR, ROR, DEC e INC, na ordem dos 3 bits altos do opcode.
    fn modify(opcode: u8) -> Modify {
        [Self::asl, Self::rol, Self::lsr, Self::ror, Self::dec, Self::inc][usize::from(opcode >> 5)]
    }

    // --- Execução ---------------------------------------------------------

    fn execute<B: SmpBus>(&mut self, bus: &mut B, opcode: u8) {
        match (opcode & 0x0f, opcode >> 4) {
            (0x0, high) if high & 1 != 0 => {
                let mask = [flag::N, flag::V, flag::C, flag::Z][usize::from(high >> 2)];
                let taken = (self.psw & mask != 0) == (high & 2 != 0);
                self.branch(bus, taken);
            }
            (0x0, _) => self.flag_instruction(bus, opcode),
            (0x1, high) => {
                self.dummy(bus);
                bus.idle();
                self.push16(bus, self.pc);
                bus.idle();
                self.pc = self.vector(bus, 0xffde - u16::from(high) * 2);
            }
            // SET1 e CLR1
            (0x2, high) => {
                let addr = self.fetch(bus);
                let addr = self.dp(addr);
                let value = bus.read(addr);
                let bit = 1 << (high >> 1);
                bus.write(addr, if high & 1 == 0 { value | bit } else { value & !bit });
            }
            // BBS e BBC
            (0x3, high) => {
                let addr = self.fetch(bus);
                let value = bus.read(self.dp(addr));
                bus.idle();
                let is_set = value >> (high >> 1) & 1 != 0;
                self.branch(bus, is_set == (high & 1 == 0));
            }
            (0x4..=0x7, 0xc | 0xd) => {
                let addr = self.operand_address(bus, opcode & 0x1f, true);
                bus.read(addr);
                bus.write(addr, self.a);
            }
            (0x4..=0x7, _) => {
                let addr = self.operand_address(bus, opcode & 0x1f, false);
                let value = bus.read(addr);
                self.a = self.alu(opcode >> 5, self.a, value);
            }
            (0x8 | 0x9, 0x0..=0xb) => self.alu_memory(bus, opcode),
            (0x8 | 0x9, _) => self.move_x(bus, opcode),
            (0xa, high) if high & 1 == 0 => self.carry_bit(bus, high >> 1),
            (0xa, _) => self.word_instruction(bus, opcode),
            (0xb, 0xc..=0xf) | (0xc, 0xc | 0xe) => self.move_y(bus, opcode),
            (0xb, _) | (0xc, 0x0 | 0x2 | 0x4 | 0x6 | 0x8 | 0xa) => {
                let addr = self.modify_address(bus, opcode);
                let value = bus.read(addr);
                let result = Self::modify(opcode)(self, value);
                bus.write(addr, result);
            }
            (0xc, 0xd) => self.implied(bus, |s| s.y = s.dec(s.y)),
            (0xc, 0xf) => self.implied(bus, |s| s.y = s.inc(s.y)),
            (0xc, _) => {
                self.dummy(bus);
                self.a = Self::modify(opcode)(self, self.a);
            }
            (0xd, _) => self.register_instruction(bus, opcode),
            (0xe, _) => self.misc_e(bus, opcode),
            _ => self.misc_f(bus, opcode),
        }
    }

    fn implied<B: SmpBus>(&mut self, bus: &mut B, operation: fn(&mut Self)) {
        self.dummy(bus);
        operation(self);
    }

    fn vector<B: SmpBus>(&self, bus: &mut B, addr: u16) -> u16 {
        let lo = bus.read(addr);
        u16::from_le_bytes([lo, bus.read(addr.wrapping_add(1))])
    }

    fn branch<B: SmpBus>(&mut self, bus: &mut B, taken: bool) {
        let offset = self.fetch(bus) as i8;
        if taken {
            bus.idle();
            bus.idle();
            self.pc = self.pc.wrapping_add_signed(i16::from(offset));
        }
    }

    fn flag_instruction<B: SmpBus>(&mut self, bus: &mut B, opcode: u8) {
        self.dummy(bus);
        match opcode {
            0x20 => self.set(flag::P, false),
            0x40 => self.set(flag::P, true),
            0x60 => self.set(flag::C, false),
            0x80 => self.set(flag::C, true),
            0xa0 | 0xc0 => {
                bus.idle();
                self.set(flag::I, opcode == 0xa0);
            }
            0xe0 => self.set(flag::V | flag::H, false),
            _ => {} // NOP
        }
    }

    /// Modos do acumulador: `mode` são os 5 bits baixos do opcode.
    fn operand_address<B: SmpBus>(&mut self, bus: &mut B, mode: u8, store: bool) -> u16 {
        match mode {
            0x04 => {
                let offset = self.fetch(bus);
                self.dp(offset)
            }
            0x05 => self.fetch16(bus),
            0x06 => {
                self.dummy(bus);
                self.dp(self.x)
            }
            0x07 => {
                let offset = self.fetch(bus);
                bus.idle();
                self.dp_word(bus, offset.wrapping_add(self.x))
            }
            0x14 => {
                let offset = self.fetch(bus);
                bus.idle();
                self.dp(offset.wrapping_add(self.x))
            }
            0x15 | 0x16 => {
                let base = self.fetch16(bus);
                bus.idle();
                base.wrapping_add(u16::from(if mode == 0x15 { self.x } else { self.y }))
            }
            _ => {
                let offset = self.fetch(bus);
                if !store {
                    bus.idle();
                }
                let base = self.dp_word(bus, offset);
                if store {
                    bus.idle();
                }
                base.wrapping_add(u16::from(self.y))
            }
        }
    }

    /// Colunas 8 e 9: imediato, `dp,#`, `dp,dp` e `(X),(Y)`.
    fn alu_memory<B: SmpBus>(&mut self, bus: &mut B, opcode: u8) {
        let operation = opcode >> 5;
        let (addr, value) = match opcode & 0x1f {
            0x08 => {
                let value = self.fetch(bus);
                self.a = self.alu(operation, self.a, value);
                return;
            }
            0x09 => {
                let source = self.fetch(bus);
                let value = bus.read(self.dp(source));
                let target = self.fetch(bus);
                (self.dp(target), value)
            }
            0x18 => {
                let value = self.fetch(bus);
                let target = self.fetch(bus);
                (self.dp(target), value)
            }
            _ => {
                self.dummy(bus);
                let value = bus.read(self.dp(self.y));
                (self.dp(self.x), value)
            }
        };
        let old = bus.read(addr);
        let result = self.alu(operation, old, value);
        // CMP gasta o mesmo tempo, sem escrever.
        if operation == 3 { bus.idle() } else { bus.write(addr, result) }
    }

    fn move_x<B: SmpBus>(&mut self, bus: &mut B, opcode: u8) {
        match opcode {
            0xc8 => {
                let value = self.fetch(bus);
                self.compare(self.x, value);
            }
            0xe8 => {
                let value = self.fetch(bus);
                self.a = self.nz(value);
            }
            _ => {
                let addr = match opcode & 0x1f {
                    0x09 => self.fetch16(bus),
                    0x18 => {
                        let offset = self.fetch(bus);
                        self.dp(offset)
                    }
                    _ => {
                        let offset = self.fetch(bus);
                        bus.idle();
                        self.dp(offset.wrapping_add(self.y))
                    }
                };
                let value = bus.read(addr);
                if opcode < 0xe0 {
                    bus.write(addr, self.x);
                } else {
                    self.x = self.nz(value);
                }
            }
        }
    }

    /// Endereço das instruções de um operando e de MOV com Y.
    fn modify_address<B: SmpBus>(&mut self, bus: &mut B, opcode: u8) -> u16 {
        if opcode & 0x0f == 0x0c {
            return self.fetch16(bus);
        }
        let mut offset = self.fetch(bus);
        if opcode & 0x10 != 0 {
            bus.idle();
            offset = offset.wrapping_add(self.x);
        }
        self.dp(offset)
    }

    fn move_y<B: SmpBus>(&mut self, bus: &mut B, opcode: u8) {
        let addr = self.modify_address(bus, opcode);
        let value = bus.read(addr);
        if opcode < 0xe0 {
            bus.write(addr, self.y);
        } else {
            self.y = self.nz(value);
        }
    }

    /// Operações entre C e um bit em qualquer endereço de 13 bits.
    fn carry_bit<B: SmpBus>(&mut self, bus: &mut B, operation: u8) {
        let operand = self.fetch16(bus);
        let (addr, bit) = (operand & 0x1fff, operand >> 13);
        let value = bus.read(addr);
        let is_set = value >> bit & 1 != 0;
        let carry = self.carry() != 0;
        match operation {
            0 | 1 => {
                bus.idle();
                self.set(flag::C, carry | (is_set != (operation == 1)));
            }
            2 | 3 => self.set(flag::C, carry & (is_set != (operation == 3))),
            4 => {
                bus.idle();
                self.set(flag::C, carry != is_set);
            }
            5 => self.set(flag::C, is_set),
            6 => {
                bus.idle();
                bus.write(addr, value & !(1 << bit) | u8::from(carry) << bit);
            }
            _ => bus.write(addr, value ^ 1 << bit),
        }
    }

    fn word_instruction<B: SmpBus>(&mut self, bus: &mut B, opcode: u8) {
        let offset = self.fetch(bus);
        let (low, high) = (self.dp(offset), self.dp(offset.wrapping_add(1)));
        let first = bus.read(low);
        match opcode {
            0x1a | 0x3a => {
                // O byte baixo é escrito antes de o alto ser lido.
                let step = if opcode == 0x3a { 1 } else { 0xffff };
                let partial = u16::from(first).wrapping_add(step);
                bus.write(low, partial as u8);
                let value = u16::from_le_bytes([first, bus.read(high)]).wrapping_add(step);
                bus.write(high, (value >> 8) as u8);
                self.nz16(value);
            }
            0x5a => {
                let value = u16::from_le_bytes([first, bus.read(high)]);
                self.set(flag::C, self.ya() >= value);
                self.nz16(self.ya().wrapping_sub(value));
            }
            0x7a | 0x9a => {
                bus.idle();
                let second = bus.read(high);
                let subtract = opcode == 0x9a;
                self.set(flag::C, subtract);
                let flip = if subtract { 0xff } else { 0 };
                self.a = self.adc(self.a, first ^ flip);
                self.y = self.adc(self.y, second ^ flip);
                self.set(flag::Z, self.ya() == 0);
            }
            0xba => {
                bus.idle();
                let value = u16::from_le_bytes([first, bus.read(high)]);
                self.set_ya(value);
                self.nz16(value);
            }
            0xda => {
                bus.write(low, self.a);
                bus.write(high, self.y);
            }
            _ => {
                let target = self.fetch(bus);
                bus.write(self.dp(target), first);
            }
        }
    }

    fn register_instruction<B: SmpBus>(&mut self, bus: &mut B, opcode: u8) {
        match opcode {
            0x8d => {
                let value = self.fetch(bus);
                self.y = self.nz(value);
            }
            0xcd => {
                let value = self.fetch(bus);
                self.x = self.nz(value);
            }
            0xad => {
                let value = self.fetch(bus);
                self.compare(self.y, value);
            }
            0x0d | 0x2d | 0x4d | 0x6d => {
                let value = [self.psw, self.a, self.x, self.y][usize::from(opcode >> 5)];
                self.dummy(bus);
                self.push(bus, value);
                bus.idle();
            }
            0x1d => self.implied(bus, |s| s.x = s.dec(s.x)),
            0x3d => self.implied(bus, |s| s.x = s.inc(s.x)),
            0x5d => self.implied(bus, |s| s.x = s.nz(s.a)),
            0x7d => self.implied(bus, |s| s.a = s.nz(s.x)),
            0x9d => self.implied(bus, |s| s.x = s.nz(s.sp)),
            0xbd => self.implied(bus, |s| s.sp = s.x),
            0xdd => self.implied(bus, |s| s.a = s.nz(s.y)),
            0xfd => self.implied(bus, |s| s.y = s.nz(s.a)),
            _ => {
                self.dummy(bus);
                bus.idle();
                self.psw ^= flag::C;
            }
        }
    }

    fn misc_e<B: SmpBus>(&mut self, bus: &mut B, opcode: u8) {
        match opcode {
            // TSET1 e TCLR1
            0x0e | 0x4e => {
                let addr = self.fetch16(bus);
                let value = bus.read(addr);
                self.nz(self.a.wrapping_sub(value));
                bus.read(addr);
                bus.write(addr, if opcode == 0x0e { value | self.a } else { value & !self.a });
            }
            0x1e | 0x5e | 0x3e | 0x7e => {
                let addr = if opcode & 0x20 == 0 {
                    self.fetch16(bus)
                } else {
                    let offset = self.fetch(bus);
                    self.dp(offset)
                };
                let value = bus.read(addr);
                self.compare(if opcode & 0x40 == 0 { self.x } else { self.y }, value);
            }
            // CBNE
            0x2e | 0xde => {
                let mut offset = self.fetch(bus);
                if opcode == 0xde {
                    bus.idle();
                    offset = offset.wrapping_add(self.x);
                }
                let value = bus.read(self.dp(offset));
                bus.idle();
                self.branch(bus, value != self.a);
            }
            // DBNZ
            0x6e => {
                let offset = self.fetch(bus);
                let addr = self.dp(offset);
                let value = bus.read(addr).wrapping_sub(1);
                bus.write(addr, value);
                self.branch(bus, value != 0);
            }
            0xfe => {
                self.dummy(bus);
                bus.idle();
                self.y = self.y.wrapping_sub(1);
                self.branch(bus, self.y != 0);
            }
            0x8e | 0xae | 0xce | 0xee => {
                self.dummy(bus);
                bus.idle();
                let value = self.pull(bus);
                match opcode {
                    0x8e => self.psw = value,
                    0xae => self.a = value,
                    0xce => self.x = value,
                    _ => self.y = value,
                }
            }
            0x9e => {
                self.dummy(bus);
                (0..10).for_each(|_| bus.idle());
                self.divide();
            }
            // DAS
            _ => {
                self.dummy(bus);
                bus.idle();
                if self.carry() == 0 || self.a > 0x99 {
                    self.a = self.a.wrapping_sub(0x60);
                    self.set(flag::C, false);
                }
                if self.psw & flag::H == 0 || self.a & 0x0f > 9 {
                    self.a = self.a.wrapping_sub(6);
                }
                self.nz(self.a);
            }
        }
    }

    fn misc_f<B: SmpBus>(&mut self, bus: &mut B, opcode: u8) {
        match opcode {
            0x0f => {
                self.dummy(bus);
                self.push16(bus, self.pc);
                self.push(bus, self.psw);
                bus.idle();
                self.pc = self.vector(bus, 0xffde);
                self.set(flag::B, true);
                self.set(flag::I, false);
            }
            0x1f => {
                let base = self.fetch16(bus);
                bus.idle();
                self.pc = self.vector(bus, base.wrapping_add(u16::from(self.x)));
            }
            0x2f => self.branch(bus, true),
            0x3f => {
                let target = self.fetch16(bus);
                bus.idle();
                self.push16(bus, self.pc);
                bus.idle();
                bus.idle();
                self.pc = target;
            }
            0x4f => {
                let target = self.fetch(bus);
                bus.idle();
                self.push16(bus, self.pc);
                bus.idle();
                self.pc = 0xff00 | u16::from(target);
            }
            0x5f => self.pc = self.fetch16(bus),
            0x6f | 0x7f => {
                self.dummy(bus);
                bus.idle();
                if opcode == 0x7f {
                    self.psw = self.pull(bus);
                }
                self.pc = self.pull16(bus);
            }
            0x8f => {
                let value = self.fetch(bus);
                let offset = self.fetch(bus);
                let addr = self.dp(offset);
                bus.read(addr);
                bus.write(addr, value);
            }
            0x9f => {
                self.dummy(bus);
                (0..3).for_each(|_| bus.idle());
                self.a = self.nz(self.a.rotate_left(4));
            }
            0xaf => {
                self.dummy(bus);
                bus.idle();
                bus.write(self.dp(self.x), self.a);
                self.x = self.x.wrapping_add(1);
            }
            0xbf => {
                self.dummy(bus);
                let value = bus.read(self.dp(self.x));
                bus.idle();
                self.a = self.nz(value);
                self.x = self.x.wrapping_add(1);
            }
            0xcf => {
                self.dummy(bus);
                (0..7).for_each(|_| bus.idle());
                self.set_ya(u16::from(self.y) * u16::from(self.a));
                self.nz(self.y);
            }
            // DAA
            0xdf => {
                self.dummy(bus);
                bus.idle();
                if self.carry() != 0 || self.a > 0x99 {
                    self.a = self.a.wrapping_add(0x60);
                    self.set(flag::C, true);
                }
                if self.psw & flag::H != 0 || self.a & 0x0f > 9 {
                    self.a = self.a.wrapping_add(6);
                }
                self.nz(self.a);
            }
            // SLEEP e STOP
            _ => {
                self.halted = true;
                self.wait_halted(bus);
            }
        }
    }

    /// `DIV YA,X`. O divisor é de 9 bits; além disso o hardware devolve um valor
    /// peculiar, mas previsível.
    fn divide(&mut self) {
        let ya = u32::from(self.ya());
        let x = u32::from(self.x);
        self.set(flag::V, self.y >= self.x);
        self.set(flag::H, self.y & 15 >= self.x & 15);
        if u32::from(self.y) < x << 1 {
            self.a = (ya / x) as u8;
            self.y = (ya % x) as u8;
        } else {
            let excess = ya - (x << 9);
            self.a = (255 - excess / (256 - x)) as u8;
            self.y = (x + excess % (256 - x)) as u8;
        }
        self.nz(self.a);
    }
}

state!(Smp { a, x, y, sp, psw, pc, halted });
