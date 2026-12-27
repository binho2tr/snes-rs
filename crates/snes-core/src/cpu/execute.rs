//! Decodificação e execução.

use super::addressing::{Access, Ea};
use super::{Bus, Cpu, State, flag};

type Rmw = fn(&mut Cpu, u16, bool) -> u16;

impl Cpu {
    pub(super) fn execute<B: Bus>(&mut self, bus: &mut B, opcode: u8) {
        use Access::{Read, Write};
        match opcode {
            // Interrupções por software
            0x00 => self.software_interrupt(bus, if self.e { 0xfffe } else { 0xffe6 }),
            0x02 => self.software_interrupt(bus, if self.e { 0xfff4 } else { 0xffe4 }),

            // Desvios
            0x10 => self.branch(bus, self.p & flag::N == 0),
            0x30 => self.branch(bus, self.p & flag::N != 0),
            0x50 => self.branch(bus, self.p & flag::V == 0),
            0x70 => self.branch(bus, self.p & flag::V != 0),
            0x80 => self.branch(bus, true),
            0x90 => self.branch(bus, self.p & flag::C == 0),
            0xb0 => self.branch(bus, self.p & flag::C != 0),
            0xd0 => self.branch(bus, self.p & flag::Z == 0),
            0xf0 => self.branch(bus, self.p & flag::Z != 0),
            0x82 => {
                let offset = self.fetch16(bus);
                self.idle(bus);
                self.pc = self.pc.wrapping_add(offset);
            }

            // Saltos
            0x4c => self.pc = self.fetch16(bus),
            0x5c => {
                let target = self.fetch_long(bus);
                self.pc = target as u16;
                self.pbr = (target >> 16) as u8;
            }
            0x6c => {
                let ptr = self.fetch16(bus);
                self.pc = self.read_pointer(bus, 0, ptr);
            }
            0xdc => {
                let ptr = self.fetch16(bus);
                self.pc = self.read_pointer(bus, 0, ptr);
                self.pbr = self.read(bus, u32::from(ptr.wrapping_add(2)));
            }
            0x7c => {
                let ptr = self.fetch16(bus).wrapping_add(self.x);
                self.idle(bus);
                self.pc = self.read_pointer(bus, self.pbr, ptr);
            }

            // Sub-rotinas. O endereço empilhado é o do último byte da instrução.
            0x20 => {
                let target = self.fetch16(bus);
                self.idle(bus);
                self.push16(bus, self.pc.wrapping_sub(1));
                self.pc = target;
            }
            0x22 => {
                let target = self.fetch16(bus);
                self.push8_new(bus, self.pbr);
                self.idle(bus);
                let bank = self.fetch(bus);
                self.push16_new(bus, self.pc.wrapping_sub(1));
                self.pc = target;
                self.pbr = bank;
                self.normalize();
            }
            0xfc => {
                let lo = self.fetch(bus);
                self.push16_new(bus, self.pc);
                let hi = self.fetch(bus);
                self.idle(bus);
                let ptr = u16::from_le_bytes([lo, hi]).wrapping_add(self.x);
                self.pc = self.read_pointer(bus, self.pbr, ptr);
                self.normalize();
            }
            0x60 => {
                self.idle(bus);
                self.idle(bus);
                self.pc = self.pull16(bus).wrapping_add(1);
                self.idle(bus);
            }
            0x6b => {
                self.idle(bus);
                self.idle(bus);
                self.pc = self.pull16_new(bus).wrapping_add(1);
                self.pbr = self.pull8_new(bus);
                self.normalize();
            }
            0x40 => {
                self.idle(bus);
                self.idle(bus);
                let p = self.pull8(bus);
                self.set_p(p);
                self.pc = self.pull16(bus);
                if !self.e {
                    self.pbr = self.pull8(bus);
                }
            }

            // Flags
            0x18 => self.implied_flag(bus, flag::C, false),
            0x38 => self.implied_flag(bus, flag::C, true),
            0x58 => self.implied_flag(bus, flag::I, false),
            0x78 => self.implied_flag(bus, flag::I, true),
            0xb8 => self.implied_flag(bus, flag::V, false),
            0xd8 => self.implied_flag(bus, flag::D, false),
            0xf8 => self.implied_flag(bus, flag::D, true),
            0xc2 => {
                let mask = self.fetch(bus);
                self.idle(bus);
                self.set_p(self.p & !mask);
            }
            0xe2 => {
                let mask = self.fetch(bus);
                self.idle(bus);
                self.set_p(self.p | mask);
            }
            0xfb => {
                self.idle(bus);
                let carry = self.p & flag::C != 0;
                self.set_flag(flag::C, self.e);
                self.e = carry;
                self.normalize();
            }

            // Pilha
            0x48 => self.push_register(bus, self.a, self.m8()),
            0xda => self.push_register(bus, self.x, self.x8()),
            0x5a => self.push_register(bus, self.y, self.x8()),
            0x08 => self.push_register(bus, u16::from(self.p), true),
            0x8b => self.push_register(bus, u16::from(self.dbr), true),
            0x4b => self.push_register(bus, u16::from(self.pbr), true),
            0x0b => {
                self.idle(bus);
                self.push16_new(bus, self.d);
                self.normalize();
            }
            0x68 => {
                let value = self.pull_register(bus, self.m8());
                self.lda(value);
            }
            0xfa => {
                let value = self.pull_register(bus, self.x8());
                self.ldx(value);
            }
            0x7a => {
                let value = self.pull_register(bus, self.x8());
                self.ldy(value);
            }
            0x28 => {
                let value = self.pull_register(bus, true);
                self.set_p(value as u8);
            }
            0xab => {
                self.idle(bus);
                self.idle(bus);
                self.dbr = self.pull8_new(bus);
                self.set_nz(u16::from(self.dbr), true);
                self.normalize();
            }
            0x2b => {
                self.idle(bus);
                self.idle(bus);
                self.d = self.pull16_new(bus);
                self.set_nz(self.d, false);
                self.normalize();
            }
            0xf4 => {
                let value = self.fetch16(bus);
                self.push16_new(bus, value);
                self.normalize();
            }
            0xd4 => {
                let ea = self.dp(bus);
                let value = self.load(bus, ea, false);
                self.push16_new(bus, value);
                self.normalize();
            }
            0x62 => {
                let offset = self.fetch16(bus);
                self.idle(bus);
                self.push16_new(bus, self.pc.wrapping_add(offset));
                self.normalize();
            }

            // Transferências
            0xaa => self.implied(bus, |c| c.ldx(c.a)),
            0xa8 => self.implied(bus, |c| c.ldy(c.a)),
            0xba => self.implied(bus, |c| c.ldx(c.s)),
            0x9b => self.implied(bus, |c| c.ldy(c.x)),
            0xbb => self.implied(bus, |c| c.ldx(c.y)),
            0x8a => self.implied(bus, |c| c.lda(c.x)),
            0x98 => self.implied(bus, |c| c.lda(c.y)),
            0x9a => self.implied(bus, |c| {
                c.s = c.x;
                c.normalize();
            }),
            0x1b => self.implied(bus, |c| {
                c.s = c.a;
                c.normalize();
            }),
            0x3b => self.implied(bus, |c| {
                c.a = c.s;
                c.set_nz(c.a, false);
            }),
            0x5b => self.implied(bus, |c| {
                c.d = c.a;
                c.set_nz(c.d, false);
            }),
            0x7b => self.implied(bus, |c| {
                c.a = c.d;
                c.set_nz(c.a, false);
            }),
            0xeb => {
                self.idle(bus);
                self.idle(bus);
                self.a = self.a.swap_bytes();
                self.set_nz(self.a, true);
            }

            // Incremento e decremento de índices
            0xe8 => self.implied(bus, |c| c.ldx(c.x.wrapping_add(1))),
            0xc8 => self.implied(bus, |c| c.ldy(c.y.wrapping_add(1))),
            0xca => self.implied(bus, |c| c.ldx(c.x.wrapping_sub(1))),
            0x88 => self.implied(bus, |c| c.ldy(c.y.wrapping_sub(1))),

            // Cópia de blocos: um byte por execução
            0x54 => self.block_move(bus, 1),
            0x44 => self.block_move(bus, 0xffff),

            // Controle
            0xea => self.idle(bus),
            0x42 => {
                // WDM pula o operando sem lê-lo.
                self.idle(bus);
                self.pc = self.pc.wrapping_add(1);
            }
            0xcb => {
                self.idle(bus);
                self.idle(bus);
                self.state = State::Waiting;
            }
            0xdb => {
                self.idle(bus);
                self.idle(bus);
                self.state = State::Stopped;
            }

            // Read-modify-write no acumulador
            0x0a => self.rmw_a(bus, Cpu::asl),
            0x2a => self.rmw_a(bus, Cpu::rol),
            0x4a => self.rmw_a(bus, Cpu::lsr),
            0x6a => self.rmw_a(bus, Cpu::ror),
            0x1a => self.rmw_a(bus, Cpu::inc),
            0x3a => self.rmw_a(bus, Cpu::dec),

            // Read-modify-write na memória
            0x04 => {
                let ea = self.dp(bus);
                self.rmw(bus, ea, Cpu::tsb);
            }
            0x0c => {
                let ea = self.abs(bus);
                self.rmw(bus, ea, Cpu::tsb);
            }
            0x14 => {
                let ea = self.dp(bus);
                self.rmw(bus, ea, Cpu::trb);
            }
            0x1c => {
                let ea = self.abs(bus);
                self.rmw(bus, ea, Cpu::trb);
            }
            0x06 | 0x0e | 0x16 | 0x1e => self.rmw_group(bus, opcode, Cpu::asl),
            0x26 | 0x2e | 0x36 | 0x3e => self.rmw_group(bus, opcode, Cpu::rol),
            0x46 | 0x4e | 0x56 | 0x5e => self.rmw_group(bus, opcode, Cpu::lsr),
            0x66 | 0x6e | 0x76 | 0x7e => self.rmw_group(bus, opcode, Cpu::ror),
            0xc6 | 0xce | 0xd6 | 0xde => self.rmw_group(bus, opcode, Cpu::dec),
            0xe6 | 0xee | 0xf6 | 0xfe => self.rmw_group(bus, opcode, Cpu::inc),

            // BIT
            0x89 => {
                let value = self.imm(bus, self.m8());
                self.bit_imm(value);
            }
            0x24 => {
                let ea = self.dp(bus);
                self.bit_mem(bus, ea);
            }
            0x2c => {
                let ea = self.abs(bus);
                self.bit_mem(bus, ea);
            }
            0x34 => {
                let ea = self.dp_indexed(bus, self.x);
                self.bit_mem(bus, ea);
            }
            0x3c => {
                let ea = self.abs_indexed(bus, self.x, Read);
                self.bit_mem(bus, ea);
            }

            // STZ
            0x64 => {
                let ea = self.dp(bus);
                self.store(bus, ea, 0, self.m8());
            }
            0x74 => {
                let ea = self.dp_indexed(bus, self.x);
                self.store(bus, ea, 0, self.m8());
            }
            0x9c => {
                let ea = self.abs(bus);
                self.store(bus, ea, 0, self.m8());
            }
            0x9e => {
                let ea = self.abs_indexed(bus, self.x, Write);
                self.store(bus, ea, 0, self.m8());
            }

            // STX e STY
            0x86 => {
                let ea = self.dp(bus);
                self.store(bus, ea, self.x, self.x8());
            }
            0x8e => {
                let ea = self.abs(bus);
                self.store(bus, ea, self.x, self.x8());
            }
            0x96 => {
                let ea = self.dp_indexed(bus, self.y);
                self.store(bus, ea, self.x, self.x8());
            }
            0x84 => {
                let ea = self.dp(bus);
                self.store(bus, ea, self.y, self.x8());
            }
            0x8c => {
                let ea = self.abs(bus);
                self.store(bus, ea, self.y, self.x8());
            }
            0x94 => {
                let ea = self.dp_indexed(bus, self.x);
                self.store(bus, ea, self.y, self.x8());
            }

            // LDX, LDY, CPX e CPY
            0xa2 | 0xa6 | 0xae | 0xb6 | 0xbe => {
                let value = self.index_operand(bus, opcode, self.y);
                self.ldx(value);
            }
            0xa0 | 0xa4 | 0xac | 0xb4 | 0xbc => {
                let value = self.index_operand(bus, opcode, self.x);
                self.ldy(value);
            }
            0xe0 | 0xe4 | 0xec => {
                let value = self.index_operand(bus, opcode, 0);
                self.compare(self.x, value, self.x8());
            }
            0xc0 | 0xc4 | 0xcc => {
                let value = self.index_operand(bus, opcode, 0);
                self.compare(self.y, value, self.x8());
            }

            // O restante é o grupo regular do acumulador
            _ => self.accumulator_group(bus, opcode),
        }
    }

    /// ORA, AND, EOR, ADC, STA, LDA, CMP e SBC: a operação está nos 3 bits
    /// altos e o modo de endereçamento nos 5 baixos.
    fn accumulator_group<B: Bus>(&mut self, bus: &mut B, opcode: u8) {
        let operation = opcode >> 5;
        let is_store = operation == 4;
        let access = if is_store { Access::Write } else { Access::Read };
        let eight = self.m8();

        let value = if opcode & 0x1f == 0x09 {
            self.imm(bus, eight)
        } else {
            let ea = match opcode & 0x1f {
                0x01 => self.dp_x_ind(bus),
                0x03 => self.stack_rel(bus),
                0x05 => self.dp(bus),
                0x07 => self.dp_long(bus),
                0x0d => self.abs(bus),
                0x0f => self.long(bus, 0),
                0x11 => self.dp_ind_y(bus, access),
                0x12 => self.dp_ind(bus),
                0x13 => self.stack_rel_ind_y(bus),
                0x15 => self.dp_indexed(bus, self.x),
                0x17 => self.dp_long_y(bus),
                0x19 => self.abs_indexed(bus, self.y, access),
                0x1d => self.abs_indexed(bus, self.x, access),
                0x1f => self.long(bus, self.x),
                _ => unreachable!("opcode {opcode:02x} fora do grupo do acumulador"),
            };
            if is_store {
                return self.store(bus, ea, self.a, eight);
            }
            self.load(bus, ea, eight)
        };
        match operation {
            0 => self.ora(value),
            1 => self.and(value),
            2 => self.eor(value),
            3 => self.adc(value),
            5 => self.lda(value),
            6 => self.compare(self.a, value, eight),
            _ => self.sbc(value),
        }
    }

    #[inline(always)]
    fn index_operand<B: Bus>(&mut self, bus: &mut B, opcode: u8, index: u16) -> u16 {
        let eight = self.x8();
        let ea = match opcode & 0x1c {
            0x00 => return self.imm(bus, eight),
            0x04 => self.dp(bus),
            0x0c => self.abs(bus),
            0x14 => self.dp_indexed(bus, index),
            _ => self.abs_indexed(bus, index, Access::Read),
        };
        self.load(bus, ea, eight)
    }

    fn ldx(&mut self, value: u16) {
        let eight = self.x8();
        self.x = if eight { value & 0xff } else { value };
        self.set_nz(self.x, eight);
    }

    fn ldy(&mut self, value: u16) {
        let eight = self.x8();
        self.y = if eight { value & 0xff } else { value };
        self.set_nz(self.y, eight);
    }

    fn bit_mem<B: Bus>(&mut self, bus: &mut B, ea: Ea) {
        let value = self.load(bus, ea, self.m8());
        self.bit(value);
    }

    #[inline(always)]
    fn rmw<B: Bus>(&mut self, bus: &mut B, ea: Ea, operation: Rmw) {
        let eight = self.m8();
        let value = self.load(bus, ea, eight);
        // Em emulação este ciclo reescreve o valor antigo, mas com VDA = 0: para
        // o SNES é um ciclo interno como o do modo nativo.
        self.idle(bus);
        let result = operation(self, value, eight);
        self.store_rmw(bus, ea, result, eight);
    }

    #[inline(always)]
    fn rmw_group<B: Bus>(&mut self, bus: &mut B, opcode: u8, operation: Rmw) {
        let ea = match opcode & 0x18 {
            0x00 => self.dp(bus),
            0x08 => self.abs(bus),
            0x10 => self.dp_indexed(bus, self.x),
            _ => self.abs_indexed(bus, self.x, Access::Write),
        };
        self.rmw(bus, ea, operation);
    }

    fn rmw_a<B: Bus>(&mut self, bus: &mut B, operation: Rmw) {
        self.idle(bus);
        let result = operation(self, self.a, self.m8());
        self.set_a(result);
    }

    #[inline(always)]
    fn implied<B: Bus>(&mut self, bus: &mut B, operation: fn(&mut Cpu)) {
        self.idle(bus);
        operation(self);
    }

    fn implied_flag<B: Bus>(&mut self, bus: &mut B, mask: u8, on: bool) {
        self.idle(bus);
        self.set_flag(mask, on);
    }

    fn push_register<B: Bus>(&mut self, bus: &mut B, value: u16, eight: bool) {
        self.idle(bus);
        if eight {
            self.push8(bus, value as u8);
        } else {
            self.push16(bus, value);
        }
    }

    fn pull_register<B: Bus>(&mut self, bus: &mut B, eight: bool) -> u16 {
        self.idle(bus);
        self.idle(bus);
        if eight { u16::from(self.pull8(bus)) } else { self.pull16(bus) }
    }

    fn read_pointer<B: Bus>(&mut self, bus: &mut B, bank: u8, addr: u16) -> u16 {
        let bank = u32::from(bank) << 16;
        let lo = self.read(bus, bank | u32::from(addr));
        let hi = self.read(bus, bank | u32::from(addr.wrapping_add(1)));
        u16::from_le_bytes([lo, hi])
    }

    #[inline(always)]
    fn branch<B: Bus>(&mut self, bus: &mut B, taken: bool) {
        let offset = self.fetch(bus) as i8;
        if !taken {
            return;
        }
        self.idle(bus);
        let target = self.pc.wrapping_add_signed(i16::from(offset));
        if self.e && (self.pc ^ target) & 0xff00 != 0 {
            self.idle(bus);
        }
        self.pc = target;
    }

    fn software_interrupt<B: Bus>(&mut self, bus: &mut B, vector: u16) {
        self.fetch(bus);
        self.enter_vector(bus, vector, self.p);
    }

    /// MVN (`step` = 1) e MVP (`step` = -1). Enquanto houver bytes, o PC volta
    /// para a própria instrução, e assim uma interrupção pode entrar no meio.
    fn block_move<B: Bus>(&mut self, bus: &mut B, step: u16) {
        let dst_bank = self.fetch(bus);
        let src_bank = self.fetch(bus);
        self.dbr = dst_bank;
        let value = self.read(bus, u32::from(src_bank) << 16 | u32::from(self.x));
        self.write(bus, u32::from(dst_bank) << 16 | u32::from(self.y), value);
        self.idle(bus);
        self.idle(bus);
        self.x = self.x.wrapping_add(step);
        self.y = self.y.wrapping_add(step);
        self.normalize();
        if self.a != 0 {
            self.pc = self.pc.wrapping_sub(3);
        }
        self.a = self.a.wrapping_sub(1);
    }
}
