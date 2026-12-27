//! Modos de endereçamento e acesso aos operandos.

use super::{Bus, Cpu};

/// Endereço efetivo e a regra para achar o segundo byte de um acesso de 16 bits.
#[derive(Clone, Copy)]
pub(super) struct Ea {
    lo: u32,
    /// Página direta e pilha ficam sempre no banco 0; o resto cruza bancos.
    bank0: bool,
}

impl Ea {
    #[inline(always)]
    fn bank0(addr: u16) -> Self {
        Self { lo: u32::from(addr), bank0: true }
    }

    #[inline(always)]
    fn long(addr: u32) -> Self {
        Self { lo: addr & 0xff_ffff, bank0: false }
    }

    #[inline(always)]
    fn hi(self) -> u32 {
        (self.lo + 1) & if self.bank0 { 0xffff } else { 0xff_ffff }
    }
}

/// Leituras indexadas só gastam o ciclo extra quando precisam; escritas e
/// read-modify-write gastam sempre.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    Read,
    Write,
}

impl Cpu {
    #[inline(always)]
    pub(super) fn fetch<B: Bus>(&mut self, bus: &mut B) -> u8 {
        let value = self.read(bus, self.pc_addr());
        self.pc = self.pc.wrapping_add(1);
        value
    }

    #[inline(always)]
    pub(super) fn fetch16<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let lo = self.fetch(bus);
        let hi = self.fetch(bus);
        u16::from_le_bytes([lo, hi])
    }

    /// Operando imediato com a largura indicada.
    #[inline(always)]
    pub(super) fn imm<B: Bus>(&mut self, bus: &mut B, eight: bool) -> u16 {
        if eight { u16::from(self.fetch(bus)) } else { self.fetch16(bus) }
    }

    #[inline(always)]
    pub(super) fn load<B: Bus>(&mut self, bus: &mut B, ea: Ea, eight: bool) -> u16 {
        let lo = self.read(bus, ea.lo);
        let hi = if eight { 0 } else { self.read(bus, ea.hi()) };
        u16::from_le_bytes([lo, hi])
    }

    #[inline(always)]
    pub(super) fn store<B: Bus>(&mut self, bus: &mut B, ea: Ea, value: u16, eight: bool) {
        self.write(bus, ea.lo, value as u8);
        if !eight {
            self.write(bus, ea.hi(), (value >> 8) as u8);
        }
    }

    /// Escrita do read-modify-write: byte alto primeiro.
    #[inline(always)]
    pub(super) fn store_rmw<B: Bus>(&mut self, bus: &mut B, ea: Ea, value: u16, eight: bool) {
        if !eight {
            self.write(bus, ea.hi(), (value >> 8) as u8);
        }
        self.write(bus, ea.lo, value as u8);
    }

    // --- Página direta ----------------------------------------------------

    /// Lê o deslocamento e paga o ciclo extra quando DL != 0.
    #[inline(always)]
    fn dp_offset<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let offset = u16::from(self.fetch(bus));
        if self.d & 0xff != 0 {
            self.idle(bus);
        }
        offset
    }

    /// `D + offset`; em emulação com DL = 0, preso à página como no 6502.
    #[inline(always)]
    fn dp_wrapped(&self, offset: u16) -> u16 {
        if self.e && self.d & 0xff == 0 {
            self.d | offset & 0xff
        } else {
            self.d.wrapping_add(offset)
        }
    }

    #[inline(always)]
    pub(super) fn dp<B: Bus>(&mut self, bus: &mut B) -> Ea {
        let offset = self.dp_offset(bus);
        Ea::bank0(self.d.wrapping_add(offset))
    }

    #[inline(always)]
    pub(super) fn dp_indexed<B: Bus>(&mut self, bus: &mut B, index: u16) -> Ea {
        let offset = self.dp_offset(bus);
        self.idle(bus);
        Ea::bank0(self.dp_wrapped(offset.wrapping_add(index)))
    }

    #[inline(always)]
    fn dp_pointer<B: Bus>(&mut self, bus: &mut B) -> u16 {
        let offset = self.dp_offset(bus);
        let lo = self.read(bus, u32::from(self.dp_wrapped(offset)));
        let hi = self.read(bus, u32::from(self.dp_wrapped(offset + 1)));
        u16::from_le_bytes([lo, hi])
    }

    /// `(dp)`
    pub(super) fn dp_ind<B: Bus>(&mut self, bus: &mut B) -> Ea {
        let ptr = self.dp_pointer(bus);
        Ea::long(self.data_addr(ptr))
    }

    /// `(dp),Y`
    pub(super) fn dp_ind_y<B: Bus>(&mut self, bus: &mut B, access: Access) -> Ea {
        let ptr = self.dp_pointer(bus);
        self.index_data(bus, ptr, self.y, access)
    }

    /// `(dp,X)`
    pub(super) fn dp_x_ind<B: Bus>(&mut self, bus: &mut B) -> Ea {
        let offset = self.dp_offset(bus);
        self.idle(bus);
        let offset = offset.wrapping_add(self.x);
        let lo = self.read(bus, u32::from(self.dp_wrapped(offset)));
        let hi = self.read(bus, u32::from(self.dp_wrapped(offset.wrapping_add(1))));
        Ea::long(self.data_addr(u16::from_le_bytes([lo, hi])))
    }

    fn dp_long_pointer<B: Bus>(&mut self, bus: &mut B) -> u32 {
        let offset = self.dp_offset(bus);
        let base = self.d.wrapping_add(offset);
        let lo = self.read(bus, u32::from(base));
        let mid = self.read(bus, u32::from(base.wrapping_add(1)));
        let hi = self.read(bus, u32::from(base.wrapping_add(2)));
        u32::from_le_bytes([lo, mid, hi, 0])
    }

    /// `[dp]`
    pub(super) fn dp_long<B: Bus>(&mut self, bus: &mut B) -> Ea {
        Ea::long(self.dp_long_pointer(bus))
    }

    /// `[dp],Y`
    pub(super) fn dp_long_y<B: Bus>(&mut self, bus: &mut B) -> Ea {
        Ea::long(self.dp_long_pointer(bus) + u32::from(self.y))
    }

    // --- Absolutos --------------------------------------------------------

    #[inline(always)]
    fn data_addr(&self, addr: u16) -> u32 {
        u32::from(self.dbr) << 16 | u32::from(addr)
    }

    #[inline(always)]
    fn index_data<B: Bus>(&mut self, bus: &mut B, base: u16, index: u16, access: Access) -> Ea {
        let base = self.data_addr(base);
        let addr = base + u32::from(index);
        if access == Access::Write || !self.x8() || (base ^ addr) & 0xff00 != 0 {
            self.idle(bus);
        }
        Ea::long(addr)
    }

    #[inline(always)]
    pub(super) fn abs<B: Bus>(&mut self, bus: &mut B) -> Ea {
        let addr = self.fetch16(bus);
        Ea::long(self.data_addr(addr))
    }

    #[inline(always)]
    pub(super) fn abs_indexed<B: Bus>(&mut self, bus: &mut B, index: u16, access: Access) -> Ea {
        let base = self.fetch16(bus);
        self.index_data(bus, base, index, access)
    }

    #[inline(always)]
    pub(super) fn fetch_long<B: Bus>(&mut self, bus: &mut B) -> u32 {
        let addr = self.fetch16(bus);
        u32::from(self.fetch(bus)) << 16 | u32::from(addr)
    }

    pub(super) fn long<B: Bus>(&mut self, bus: &mut B, index: u16) -> Ea {
        Ea::long(self.fetch_long(bus) + u32::from(index))
    }

    // --- Relativos à pilha ------------------------------------------------

    /// `sr,S`
    pub(super) fn stack_rel<B: Bus>(&mut self, bus: &mut B) -> Ea {
        let offset = u16::from(self.fetch(bus));
        self.idle(bus);
        Ea::bank0(self.s.wrapping_add(offset))
    }

    /// `(sr,S),Y`
    pub(super) fn stack_rel_ind_y<B: Bus>(&mut self, bus: &mut B) -> Ea {
        let ptr_addr = self.stack_rel(bus);
        let ptr = self.load(bus, ptr_addr, false);
        self.idle(bus);
        Ea::long(self.data_addr(ptr) + u32::from(self.y))
    }
}
