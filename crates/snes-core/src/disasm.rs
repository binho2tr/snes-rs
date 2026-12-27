//! Disassembler do 65C816, para os traces.

use alloc::format;
use alloc::string::String;

#[derive(Clone, Copy)]
enum Mode {
    Imp,
    Acc,
    Imm8,
    /// Imediato do tamanho do acumulador.
    ImmM,
    /// Imediato do tamanho dos índices.
    ImmX,
    Dp,
    DpX,
    DpY,
    DpInd,
    DpIndX,
    DpIndY,
    DpLong,
    DpLongY,
    Sr,
    SrIndY,
    Abs,
    AbsX,
    AbsY,
    AbsInd,
    AbsIndX,
    AbsLong,
    Long,
    LongX,
    Rel8,
    Rel16,
    Block,
}
use Mode::*;

/// Texto e tamanho em bytes da instrução em `bytes`. `m8` e `x8` dizem se o
/// acumulador e os índices estão em 8 bits.
pub fn disassemble(bytes: [u8; 4], pc: u16, m8: bool, x8: bool) -> (String, u16) {
    let [opcode, b1, b2, b3] = bytes;
    let (name, mode) = OPCODES[usize::from(opcode)];
    let word = u16::from_le_bytes([b1, b2]);
    let long = format!("${b3:02X}{word:04X}");
    let immediate =
        |eight| if eight { (format!("#${b1:02X}"), 2) } else { (format!("#${word:04X}"), 3) };
    let (operand, size) = match mode {
        Imp => (String::new(), 1),
        Acc => (String::from("A"), 1),
        Imm8 => immediate(true),
        ImmM => immediate(m8),
        ImmX => immediate(x8),
        Dp => (format!("${b1:02X}"), 2),
        DpX => (format!("${b1:02X},X"), 2),
        DpY => (format!("${b1:02X},Y"), 2),
        DpInd => (format!("(${b1:02X})"), 2),
        DpIndX => (format!("(${b1:02X},X)"), 2),
        DpIndY => (format!("(${b1:02X}),Y"), 2),
        DpLong => (format!("[${b1:02X}]"), 2),
        DpLongY => (format!("[${b1:02X}],Y"), 2),
        Sr => (format!("${b1:02X},S"), 2),
        SrIndY => (format!("(${b1:02X},S),Y"), 2),
        Abs => (format!("${word:04X}"), 3),
        AbsX => (format!("${word:04X},X"), 3),
        AbsY => (format!("${word:04X},Y"), 3),
        AbsInd => (format!("(${word:04X})"), 3),
        AbsIndX => (format!("(${word:04X},X)"), 3),
        AbsLong => (format!("[${word:04X}]"), 3),
        Long => (long, 4),
        LongX => (format!("{long},X"), 4),
        Rel8 => {
            (format!("${:04X}", pc.wrapping_add(2).wrapping_add_signed(i16::from(b1 as i8))), 2)
        }
        Rel16 => (format!("${:04X}", pc.wrapping_add(3).wrapping_add(word)), 3),
        // No código, o banco de destino vem antes do de origem.
        Block => (format!("${b2:02X},${b1:02X}"), 3),
    };
    let text = if operand.is_empty() { name.into() } else { format!("{name} {operand}") };
    (text, size)
}

#[rustfmt::skip]
const OPCODES: [(&str, Mode); 256] = [
    // 00
    ("BRK", Imm8), ("ORA", DpIndX), ("COP", Imm8), ("ORA", Sr), ("TSB", Dp), ("ORA", Dp), ("ASL", Dp), ("ORA", DpLong),
    ("PHP", Imp), ("ORA", ImmM), ("ASL", Acc), ("PHD", Imp), ("TSB", Abs), ("ORA", Abs), ("ASL", Abs), ("ORA", Long),
    // 10
    ("BPL", Rel8), ("ORA", DpIndY), ("ORA", DpInd), ("ORA", SrIndY), ("TRB", Dp), ("ORA", DpX), ("ASL", DpX), ("ORA", DpLongY),
    ("CLC", Imp), ("ORA", AbsY), ("INC", Acc), ("TCS", Imp), ("TRB", Abs), ("ORA", AbsX), ("ASL", AbsX), ("ORA", LongX),
    // 20
    ("JSR", Abs), ("AND", DpIndX), ("JSL", Long), ("AND", Sr), ("BIT", Dp), ("AND", Dp), ("ROL", Dp), ("AND", DpLong),
    ("PLP", Imp), ("AND", ImmM), ("ROL", Acc), ("PLD", Imp), ("BIT", Abs), ("AND", Abs), ("ROL", Abs), ("AND", Long),
    // 30
    ("BMI", Rel8), ("AND", DpIndY), ("AND", DpInd), ("AND", SrIndY), ("BIT", DpX), ("AND", DpX), ("ROL", DpX), ("AND", DpLongY),
    ("SEC", Imp), ("AND", AbsY), ("DEC", Acc), ("TSC", Imp), ("BIT", AbsX), ("AND", AbsX), ("ROL", AbsX), ("AND", LongX),
    // 40
    ("RTI", Imp), ("EOR", DpIndX), ("WDM", Imm8), ("EOR", Sr), ("MVP", Block), ("EOR", Dp), ("LSR", Dp), ("EOR", DpLong),
    ("PHA", Imp), ("EOR", ImmM), ("LSR", Acc), ("PHK", Imp), ("JMP", Abs), ("EOR", Abs), ("LSR", Abs), ("EOR", Long),
    // 50
    ("BVC", Rel8), ("EOR", DpIndY), ("EOR", DpInd), ("EOR", SrIndY), ("MVN", Block), ("EOR", DpX), ("LSR", DpX), ("EOR", DpLongY),
    ("CLI", Imp), ("EOR", AbsY), ("PHY", Imp), ("TCD", Imp), ("JML", Long), ("EOR", AbsX), ("LSR", AbsX), ("EOR", LongX),
    // 60
    ("RTS", Imp), ("ADC", DpIndX), ("PER", Rel16), ("ADC", Sr), ("STZ", Dp), ("ADC", Dp), ("ROR", Dp), ("ADC", DpLong),
    ("PLA", Imp), ("ADC", ImmM), ("ROR", Acc), ("RTL", Imp), ("JMP", AbsInd), ("ADC", Abs), ("ROR", Abs), ("ADC", Long),
    // 70
    ("BVS", Rel8), ("ADC", DpIndY), ("ADC", DpInd), ("ADC", SrIndY), ("STZ", DpX), ("ADC", DpX), ("ROR", DpX), ("ADC", DpLongY),
    ("SEI", Imp), ("ADC", AbsY), ("PLY", Imp), ("TDC", Imp), ("JMP", AbsIndX), ("ADC", AbsX), ("ROR", AbsX), ("ADC", LongX),
    // 80
    ("BRA", Rel8), ("STA", DpIndX), ("BRL", Rel16), ("STA", Sr), ("STY", Dp), ("STA", Dp), ("STX", Dp), ("STA", DpLong),
    ("DEY", Imp), ("BIT", ImmM), ("TXA", Imp), ("PHB", Imp), ("STY", Abs), ("STA", Abs), ("STX", Abs), ("STA", Long),
    // 90
    ("BCC", Rel8), ("STA", DpIndY), ("STA", DpInd), ("STA", SrIndY), ("STY", DpX), ("STA", DpX), ("STX", DpY), ("STA", DpLongY),
    ("TYA", Imp), ("STA", AbsY), ("TXS", Imp), ("TXY", Imp), ("STZ", Abs), ("STA", AbsX), ("STZ", AbsX), ("STA", LongX),
    // A0
    ("LDY", ImmX), ("LDA", DpIndX), ("LDX", ImmX), ("LDA", Sr), ("LDY", Dp), ("LDA", Dp), ("LDX", Dp), ("LDA", DpLong),
    ("TAY", Imp), ("LDA", ImmM), ("TAX", Imp), ("PLB", Imp), ("LDY", Abs), ("LDA", Abs), ("LDX", Abs), ("LDA", Long),
    // B0
    ("BCS", Rel8), ("LDA", DpIndY), ("LDA", DpInd), ("LDA", SrIndY), ("LDY", DpX), ("LDA", DpX), ("LDX", DpY), ("LDA", DpLongY),
    ("CLV", Imp), ("LDA", AbsY), ("TSX", Imp), ("TYX", Imp), ("LDY", AbsX), ("LDA", AbsX), ("LDX", AbsY), ("LDA", LongX),
    // C0
    ("CPY", ImmX), ("CMP", DpIndX), ("REP", Imm8), ("CMP", Sr), ("CPY", Dp), ("CMP", Dp), ("DEC", Dp), ("CMP", DpLong),
    ("INY", Imp), ("CMP", ImmM), ("DEX", Imp), ("WAI", Imp), ("CPY", Abs), ("CMP", Abs), ("DEC", Abs), ("CMP", Long),
    // D0
    ("BNE", Rel8), ("CMP", DpIndY), ("CMP", DpInd), ("CMP", SrIndY), ("PEI", DpInd), ("CMP", DpX), ("DEC", DpX), ("CMP", DpLongY),
    ("CLD", Imp), ("CMP", AbsY), ("PHX", Imp), ("STP", Imp), ("JML", AbsLong), ("CMP", AbsX), ("DEC", AbsX), ("CMP", LongX),
    // E0
    ("CPX", ImmX), ("SBC", DpIndX), ("SEP", Imm8), ("SBC", Sr), ("CPX", Dp), ("SBC", Dp), ("INC", Dp), ("SBC", DpLong),
    ("INX", Imp), ("SBC", ImmM), ("NOP", Imp), ("XBA", Imp), ("CPX", Abs), ("SBC", Abs), ("INC", Abs), ("SBC", Long),
    // F0
    ("BEQ", Rel8), ("SBC", DpIndY), ("SBC", DpInd), ("SBC", SrIndY), ("PEA", Abs), ("SBC", DpX), ("INC", DpX), ("SBC", DpLongY),
    ("SED", Imp), ("SBC", AbsY), ("PLX", Imp), ("XCE", Imp), ("JSR", AbsIndX), ("SBC", AbsX), ("INC", AbsX), ("SBC", LongX),
];
