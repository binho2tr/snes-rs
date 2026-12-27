//! Interrupções, WAI, STP e reset: o que os testes por instrução não cobrem.

use snes_core::cpu::{State, flag};
use snes_core::{Bus, Cpu};

const NMI_HANDLER: u16 = 0x9000;
const IRQ_HANDLER: u16 = 0xa000;
const PROGRAM: u16 = 0x8000;

struct TestBus {
    ram: Vec<u8>,
    cycles: u32,
    nmi: bool,
    irq: bool,
    /// Ativa a linha IRQ depois deste número de ciclos.
    irq_after: Option<u32>,
}

impl TestBus {
    fn new(program: &[u8]) -> Self {
        let mut ram = vec![0xea; 0x1_0000];
        ram[PROGRAM as usize..][..program.len()].copy_from_slice(program);
        for (vector, target) in [
            (0xffea, NMI_HANDLER),
            (0xffee, IRQ_HANDLER),
            (0xfffa, NMI_HANDLER),
            (0xfffc, PROGRAM),
            (0xfffe, IRQ_HANDLER),
        ] {
            ram[vector..vector + 2].copy_from_slice(&target.to_le_bytes());
        }
        Self { ram, cycles: 0, nmi: false, irq: false, irq_after: None }
    }

    fn tick(&mut self) {
        self.cycles += 1;
        if self.irq_after == Some(self.cycles) {
            self.irq = true;
        }
    }
}

impl Bus for TestBus {
    fn read(&mut self, addr: u32) -> u8 {
        self.tick();
        self.ram[addr as usize & 0xffff]
    }
    fn write(&mut self, addr: u32, value: u8) {
        self.tick();
        self.ram[addr as usize & 0xffff] = value;
    }
    fn idle(&mut self) {
        self.tick();
    }
    fn nmi_line(&self) -> bool {
        self.nmi
    }
    fn irq_line(&self) -> bool {
        self.irq
    }
}

/// CPU em modo nativo, no início do programa, com o P indicado.
fn native(p: u8) -> Cpu {
    let mut cpu = Cpu::new();
    (cpu.pc, cpu.s, cpu.p) = (PROGRAM, 0x1fff, p);
    cpu
}

#[test]
fn reset_entra_em_emulacao_pelo_vetor() {
    let mut bus = TestBus::new(&[]);
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    assert!(cpu.e);
    assert_eq!((cpu.pc, cpu.pbr, cpu.s), (PROGRAM, 0, 0x01fd));
    assert_eq!(cpu.p & (flag::M | flag::X | flag::I | flag::D), flag::M | flag::X | flag::I);
}

#[test]
fn nmi_dispara_uma_vez_por_borda() {
    let mut bus = TestBus::new(&[]);
    let mut cpu = native(flag::I);
    bus.nmi = true;
    cpu.step(&mut bus); // NOP: a borda é vista aqui
    bus.cycles = 0;
    cpu.step(&mut bus);
    assert_eq!((cpu.pc, bus.cycles), (NMI_HANDLER, 8));
    // A linha continua ativa, mas sem nova borda não há outra NMI.
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, NMI_HANDLER + 2);
}

#[test]
fn irq_respeita_i_e_salva_o_estado() {
    let mut bus = TestBus::new(&[]);
    bus.irq = true;
    let mut masked = native(flag::I);
    masked.step(&mut bus);
    masked.step(&mut bus);
    assert_eq!(masked.pc, PROGRAM + 2);

    let mut cpu = native(flag::D | flag::C);
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, IRQ_HANDLER);
    assert_eq!(cpu.p, flag::I | flag::C, "entra com I = 1 e D = 0");
    assert_eq!(bus.ram[0x1ffc..=0x1fff], [flag::D | flag::C, 0x01, 0x80, 0x00]);
}

#[test]
fn irq_em_emulacao_empilha_b_zerado() {
    let mut bus = TestBus::new(&[]);
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    cpu.p &= !flag::I;
    bus.irq = true;
    cpu.step(&mut bus);
    bus.cycles = 0;
    cpu.step(&mut bus);
    assert_eq!((cpu.pc, bus.cycles), (IRQ_HANDLER, 7));
    assert_eq!(bus.ram[0x01fb] & flag::B, 0);
}

#[test]
fn cli_atrasa_a_irq_em_uma_instrucao() {
    let mut bus = TestBus::new(&[0x58, 0xea]); // CLI; NOP
    bus.irq = true;
    let mut cpu = native(flag::I);
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, PROGRAM + 2, "o NOP depois do CLI ainda executa");
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, IRQ_HANDLER);
}

#[test]
fn sei_nao_barra_irq_ja_amostrada() {
    let mut bus = TestBus::new(&[0x78]); // SEI
    bus.irq = true;
    let mut cpu = native(0);
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, IRQ_HANDLER);
}

#[test]
fn irq_no_ultimo_ciclo_fica_para_a_proxima() {
    // NOP tem 2 ciclos. Ativa após o 1º: atendida em seguida. Após o 2º: não.
    for (after, expected) in [(1, IRQ_HANDLER), (2, PROGRAM + 2)] {
        let mut bus = TestBus::new(&[]);
        bus.irq_after = Some(after);
        let mut cpu = native(0);
        cpu.step(&mut bus);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc, expected, "IRQ após o ciclo {after}");
    }
}

#[test]
fn wai_espera_e_segue_sem_atender_com_i_ligado() {
    let mut bus = TestBus::new(&[0xcb]); // WAI
    let mut cpu = native(flag::I);
    for _ in 0..50 {
        cpu.step(&mut bus);
    }
    assert_eq!((cpu.state, cpu.pc), (State::Waiting, PROGRAM + 1));
    bus.irq = true;
    cpu.step(&mut bus);
    assert_eq!(cpu.state, State::Running);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, PROGRAM + 2);
}

#[test]
fn wai_atende_a_irq_com_i_desligado() {
    let mut bus = TestBus::new(&[0xcb]);
    let mut cpu = native(0);
    cpu.step(&mut bus);
    bus.irq = true;
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, IRQ_HANDLER);
}

#[test]
fn interrupcao_que_chega_durante_o_wai_entra_antes_da_proxima_instrucao() {
    let mut bus = TestBus::new(&[0xcb]);
    bus.irq_after = Some(20);
    let mut cpu = native(0);
    while cpu.pc != IRQ_HANDLER {
        cpu.step(&mut bus);
        assert_ne!(cpu.pc, PROGRAM + 2, "executou o NOP depois do WAI");
    }
    assert_eq!(bus.ram[0x1ffd..=0x1ffe], [0x01, 0x80], "volta para depois do WAI");
}

#[test]
fn stp_so_sai_com_reset() {
    let mut bus = TestBus::new(&[0xdb]);
    let mut cpu = native(0);
    cpu.step(&mut bus);
    bus.irq = true;
    bus.nmi = true;
    for _ in 0..10 {
        cpu.step(&mut bus);
    }
    assert_eq!(cpu.state, State::Stopped);
    cpu.reset(&mut bus);
    assert_eq!((cpu.state, cpu.pc), (State::Running, PROGRAM));
}

#[test]
fn irq_interrompe_mvn_e_o_bloco_termina_depois() {
    // MVN $00,$00 copiando 4 bytes de $1000 para $2000, com RTI no handler.
    let mut bus = TestBus::new(&[0x54, 0x00, 0x00]);
    bus.ram[0x1000..0x1004].copy_from_slice(&[1, 2, 3, 4]);
    bus.ram[IRQ_HANDLER as usize] = 0x40;
    let mut cpu = native(0);
    (cpu.a, cpu.x, cpu.y) = (3, 0x1000, 0x2000);
    bus.irq = true;
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert_eq!((cpu.pc, cpu.a), (IRQ_HANDLER, 2), "entrou no meio do bloco");
    bus.irq = false;
    for _ in 0..4 {
        cpu.step(&mut bus);
    }
    assert_eq!((cpu.pc, cpu.a), (PROGRAM + 3, 0xffff));
    assert_eq!(bus.ram[0x2000..0x2004], [1, 2, 3, 4]);
}
