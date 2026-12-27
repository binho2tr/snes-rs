//! Os chips dos cartuchos, vistos pelo barramento da CPU principal.

use snes_core::{Bus, Cartridge, System};

/// ROM de 64 KB com o chip indicado e um programa para ele em $00:9000.
fn cartridge(map_mode: u8, chipset: u8, program: &[u8]) -> Cartridge {
    let mut rom = vec![0; 0x1_0000];
    rom[0] = 0x78;
    rom[0x1000..0x1000 + program.len()].copy_from_slice(program);
    rom[0x7fc0..0x7fd5].fill(b'T');
    rom[0x7fd5] = map_mode;
    rom[0x7fd6] = chipset;
    rom[0x7fdc..0x7fe0].copy_from_slice(&[0xff, 0xff, 0, 0]);
    rom[0x7ffc..0x7ffe].copy_from_slice(&[0x00, 0x80]);
    Cartridge::load(&rom).unwrap()
}

fn wait(system: &mut System) {
    for _ in 0..2000 {
        system.idle();
    }
}

/// Liga o SuperFX com acesso à ROM e à RAM e executa o programa até o fim.
fn run_superfx(program: &[u8]) -> System {
    let mut system = System::new(cartridge(0x20, 0x13, program));
    for (addr, value) in [(0x303a, 0x18), (0x3034, 0), (0x301e, 0x00), (0x301f, 0x90)] {
        system.write(addr, value);
    }
    wait(&mut system);
    assert_eq!(system.read(0x3030) & 0x20, 0, "o programa não terminou");
    system
}

#[test]
fn superfx_grava_na_ram_antes_de_parar() {
    // IWT R1,#$1234; IWT R3,#$0010; FROM R1; STW (R3); STOP
    let mut system = run_superfx(&[0xf1, 0x34, 0x12, 0xf3, 0x10, 0x00, 0xb1, 0x33, 0x00, 0x01]);
    assert_eq!([system.read(0x70_0010), system.read(0x70_0011)], [0x34, 0x12]);
    // A mesma RAM aparece em $6000.
    assert_eq!(system.read(0x00_6010), 0x34);
}

#[test]
fn superfx_avisa_o_fim_por_irq() {
    let mut system = run_superfx(&[0x00, 0x01]);
    assert!(system.irq_line());
    assert_eq!(system.read(0x3031) & 0x80, 0x80);
    assert!(!system.irq_line(), "a leitura confirma a interrupção");
}

#[test]
fn superfx_executa_a_instrucao_depois_do_desvio() {
    // BRA +1; INC R0; INC R5; INC R6; STOP: pula o INC R5, mas não o INC R0.
    let mut system = run_superfx(&[0x05, 0x02, 0xd0, 0xd5, 0xd6, 0x00, 0x01]);
    assert_eq!([0x3000, 0x300a, 0x300c].map(|r| system.read(r)), [1, 0, 1]);
}

#[test]
fn superfx_toma_a_rom_da_cpu_enquanto_roda() {
    // Laço infinito: BRA para si mesmo
    let mut system = System::new(cartridge(0x20, 0x13, &[0x05, 0xfe, 0x01]));
    for (addr, value) in [(0x303a, 0x18), (0x301e, 0x00), (0x301f, 0x90)] {
        system.write(addr, value);
    }
    wait(&mut system);
    // A CPU vê vetores fixos, que levam a rotinas na WRAM.
    assert_eq!([system.read(0xffea), system.read(0xffeb)], [0x08, 0x01]);
    system.write(0x3030, 0);
    assert_eq!(system.read(0x00_8000), 0x78);
}

/// Solta o SA-1 do reset com início em $9000.
fn start_sa1(system: &mut System) {
    for (addr, value) in [(0x2203, 0x00), (0x2204, 0x90), (0x2201, 0x80), (0x2200, 0x00)] {
        system.write(addr, value);
    }
    wait(system);
}

/// `LDA #valor; STA endereço` para cada par, e STP no fim.
fn sa1_program(writes: &[(u16, u8)]) -> Vec<u8> {
    let mut program = Vec::new();
    for &(addr, value) in writes {
        let [lo, hi] = addr.to_le_bytes();
        program.extend([0xa9, value, 0x8d, lo, hi]);
    }
    program.push(0xdb);
    program
}

#[test]
fn sa1_divide_a_iram_e_interrompe_a_cpu() {
    let program = sa1_program(&[(0x3010, 0x2a), (0x0011, 0x2b), (0x2209, 0x85)]);
    let mut system = System::new(cartridge(0x23, 0x34, &program));
    assert_eq!(system.read(0x3010), 0, "parado até sair do reset");
    start_sa1(&mut system);
    assert_eq!([system.read(0x3010), system.read(0x3011)], [0x2a, 0x2b]);
    assert_eq!(system.read(0x2300) & 0x8f, 0x85);
    assert!(system.irq_line());
    system.write(0x2202, 0x80);
    assert!(!system.irq_line());
}

#[test]
fn sa1_multiplica_e_divide_com_sinal() {
    // -100 * 7 e -100 / 7, copiando 4 bytes de cada resultado para a I-RAM.
    let mut program = Vec::new();
    for (mode, dest) in [(0u8, 0x20u8), (1, 0x30)] {
        let setup = [(0x2250, mode), (0x2251, 0x9c), (0x2252, 0xff), (0x2253, 7), (0x2254, 0)];
        program.extend(&sa1_program(&setup)[..25]);
        for i in 0..4 {
            program.extend([0xad, 0x06 + i, 0x23, 0x85, dest + i]); // LDA $2306; STA dp
        }
    }
    program.push(0xdb);
    let mut system = System::new(cartridge(0x23, 0x34, &program));
    start_sa1(&mut system);
    let mut result =
        |base: u32| i32::from_le_bytes([0, 1, 2, 3].map(|i| system.read(0x3000 + base + i)));
    assert_eq!(result(0x20), -700);
    // Quociente -15 e resto 5: o resto nunca é negativo.
    assert_eq!(result(0x30), 5 << 16 | 0xfff1);
}

#[test]
fn sa1_converte_bitmap_em_tiles() {
    // Conversão tipo 1, 4 bits por pixel, imagem de 1 tile de largura.
    let program = sa1_program(&[
        (0x2227, 0x80),
        (0x2230, 0xb0),
        (0x2231, 0x01),
        (0x2232, 0),
        (0x2233, 0),
        (0x2234, 0),
        (0x2235, 0),
        (0x2236, 0),
    ]);
    let mut system = System::new(cartridge(0x23, 0x34, &program));
    system.write(0x2226, 0x80);
    // Primeira linha: pixels 1, 2, 4, 8, 0, 0, 0, 15.
    for (i, byte) in [0x21, 0x84, 0x00, 0xf0].into_iter().enumerate() {
        system.write(0x40_0000 + i as u32, byte);
    }
    for i in 4..32 {
        system.write(0x40_0000 + i, 0);
    }
    start_sa1(&mut system);
    let tile: Vec<u8> = (0..32).map(|i| system.read(0x40_0000 + i)).collect();
    assert_eq!([tile[0], tile[1], tile[16], tile[17]], [0x81, 0x41, 0x21, 0x11]);
    assert_eq!(tile[2], 0);
}

#[test]
fn religar_reinicia_o_chip_e_preserva_a_ram() {
    let system = run_superfx(&[0xf1, 0x34, 0x12, 0xf3, 0x10, 0x00, 0xb1, 0x33, 0x00, 0x01]);
    let mut again = System::new(system.cart);
    assert_eq!(again.read(0x70_0010), 0x34);
    assert_eq!(again.read(0x3002), 0, "R1 zerado");
    again.write(0x303a, 0x18);
    again.write(0x301e, 0x00);
    again.write(0x301f, 0x90);
    wait(&mut again);
    assert_eq!(again.read(0x3002), 0x34, "o chip volta a executar");
}

/// Escreve o programa em $01:8000, põe-no no cache do CX4 e o executa.
fn run_cx4(program: &[u16], setup: &[(u32, u8)]) -> System {
    let bytes: Vec<u8> = program.iter().flat_map(|word| word.to_le_bytes()).collect();
    let mut system = System::new(cartridge(0x20, 0xf3, &bytes));
    for &(addr, value) in setup {
        system.write(addr, value);
    }
    // Base $009000, página 0, posição 0
    for (addr, value) in [(0x7f49, 0x00), (0x7f4a, 0x90), (0x7f4b, 0), (0x7f51, 1)] {
        system.write(addr, value);
    }
    for (addr, value) in [(0x7f4d, 0), (0x7f4e, 0), (0x7f4f, 0)] {
        system.write(addr, value);
    }
    assert_eq!(system.read(0x7f5e) & 0x40, 0x40, "ocupado enquanto executa");
    wait(&mut system);
    assert_eq!(system.read(0x7f5e) & 0x40, 0, "o programa não terminou");
    system
}

#[test]
fn cx4_multiplica_com_sinal() {
    // LD A,R0; MUL R1; ST R2,MULL (via A); ST R3,MULH; HALT
    let program = [0x6060, 0x9861, 0x6002, 0xe062, 0x6001, 0xe063, 0xfc00];
    // R0 = -100, R1 = 7
    let setup =
        [(0x7f80, 0x9c), (0x7f81, 0xff), (0x7f82, 0xff), (0x7f83, 7), (0x7f84, 0), (0x7f85, 0)];
    let mut system = run_cx4(&program, &setup);
    let result = [0x7f86, 0x7f87, 0x7f88, 0x7f89].map(|addr| system.read(addr));
    assert_eq!(i32::from_le_bytes(result), -700);
}

#[test]
fn cx4_le_a_tabela_de_senos_e_grava_na_ram() {
    // RDROM $240 (seno de 45 graus); LD A,ROM; ST RAM,A; WRRAM 0..2; HALT
    let program = [0x7640, 0x6008, 0xe00c, 0xec10, 0xed11, 0xee12, 0xfc00];
    let mut system = run_cx4(&program, &[]);
    assert_eq!([0x6010, 0x6011, 0x6012].map(|a| system.read(a)), [0xf3, 0x04, 0xb5]);
}

#[test]
fn cx4_copia_da_rom_por_dma() {
    let mut system = System::new(cartridge(0x20, 0xf3, &[1, 2, 3, 4]));
    let registers = [0x00, 0x90, 0x00, 4, 0, 0x20, 0x60, 0x00];
    for (i, value) in registers.into_iter().enumerate() {
        system.write(0x7f40 + i as u32, value);
    }
    // Enquanto copia, o chip toma a ROM da CPU.
    assert_ne!(system.read(0x00_8000), 0x78);
    wait(&mut system);
    assert_eq!([0x6020, 0x6021, 0x6022, 0x6023].map(|a| system.read(a)), [1, 2, 3, 4]);
    assert_eq!(system.read(0x00_8000), 0x78);
}

fn dsp4(system: &mut System, words: &[i16]) {
    for byte in words.iter().flat_map(|word| word.to_le_bytes()) {
        system.write(0x30_8000, byte);
    }
}

fn dsp4_word(system: &mut System) -> i16 {
    i16::from_le_bytes([system.read(0x30_8000), system.read(0x30_8000)])
}

#[test]
fn dsp4_multiplica_e_sinaliza_pronto() {
    let mut system = System::new(cartridge(0x30, 0x03, &[]));
    assert_eq!(system.read(0x30_c000), 0x80);
    dsp4(&mut system, &[0x0000, -300, 200]);
    let low = dsp4_word(&mut system) as u16;
    let high = dsp4_word(&mut system);
    assert_eq!(i32::from(high) << 16 | i32::from(low), -60_000);
    assert_eq!(system.read(0x30_8000), 0xff, "sem mais resposta");
}

#[test]
fn dsp4_monta_sprites_e_a_tabela_alta() {
    let mut system = System::new(cartridge(0x30, 0x03, &[]));
    dsp4(&mut system, &[0x0003]); // Um jogador
    dsp4(&mut system, &[0x0005]); // Limpa a OAM
    dsp4(&mut system, &[0x000b, 40, 60, 0x1234]);
    assert_eq!([(); 3].map(|()| dsp4_word(&mut system)), [1, 60 << 8 | 40, 0x1234]);
    // Fora da tela pela esquerda: liga o bit alto de x do segundo sprite.
    dsp4(&mut system, &[0x000b, -4, 60, 0x1234]);
    assert_eq!([(); 3].map(|()| dsp4_word(&mut system)), [1, 60 << 8 | 0xfc, 0x1234]);
    dsp4(&mut system, &[0x0006]);
    let high = [(); 16].map(|()| dsp4_word(&mut system));
    assert_eq!((high[0], &high[1..]), (0b0100, &[0; 15][..]));
}

/// ROM com DSP-1. Conforme o mapa e o tamanho, o chip muda de lugar.
fn dsp1_cartridge(map_mode: u8, size: usize) -> Cartridge {
    let mut rom = vec![0; size];
    let base = if map_mode & 1 == 0 { 0x7fc0 } else { 0xffc0 };
    rom[base & !0x7fff] = 0x78;
    rom[base..base + 0x15].fill(b'T');
    rom[base + 0x15] = map_mode;
    rom[base + 0x16] = 0x03;
    rom[base + 0x1c..base + 0x20].copy_from_slice(&[0xff, 0xff, 0, 0]);
    rom[base + 0x3c..base + 0x3e].copy_from_slice(&[0x00, 0x80]);
    Cartridge::load(&rom).unwrap()
}

/// Manda um comando ao DSP-1 e lê a resposta.
fn dsp1(system: &mut System, port: u32, command: u8, input: &[i16], count: usize) -> Vec<i16> {
    system.write(port, command);
    for byte in input.iter().flat_map(|word| word.to_le_bytes()) {
        system.write(port, byte);
    }
    let mut word = || i16::from_le_bytes([system.read(port), system.read(port)]);
    (0..count).map(|_| word()).collect()
}

/// Comando, entrada e resposta esperada, conferidas com o DSP-1 do bsnes.
#[rustfmt::skip]
const DSP1: [(u8, &[i16], &[i16]); 15] = [
    (0x00, &[-12345, 23456], &[-8837]),
    (0x10, &[4660, 0], &[28802, 3]),
    (0x04, &[8192, 1000], &[707, 707]),
    (0x28, &[300, -400, 1200], &[1299]),
    (0x0c, &[16384, 100, 200], &[199, -99]),
    (0x1c, &[4096, 8192, 12288, 1000, 2000, 3000], &[-928, 3621, -85]),
    (0x14, &[100, 200, 300, 400, 500, 600], &[485, 710, 892]),
    (0x11, &[32767, 4096, 8192, 12288], &[]),
    (0x1d, &[1000, 2000, 3000], &[1115, -503, 1412]),
    (0x13, &[1000, 2000, 3000], &[1230, 1402, 104]),
    (0x1b, &[1000, 2000, 3000], &[1116]),
    (0x02, &[1024, 1280, 32, 256, 192, 8192, 13312], &[0, -58, 1096, 1207]),
    (0x06, &[896, 1152, 0], &[-131, 22, 184]),
    (0x0e, &[10, 20], &[1035, 1267]),
    (0x0a, &[0], &[348, -1202, 348, 1201, 348, -1202, 348, 1201]),
];

#[test]
fn dsp1_responde_nos_tres_enderecos() {
    let places = [
        (0x20, 0x8_0000, 0x20_8000, 0x20_c000),
        (0x20, 0x20_0000, 0x60_0000, 0x60_4000),
        (0x21, 0x8_0000, 0x00_6000, 0x00_7000),
    ];
    for (map_mode, size, data, status) in places {
        let mut system = System::new(dsp1_cartridge(map_mode, size));
        assert_eq!(system.read(status), 0x84, "à espera de comando");
        for (command, input, expected) in DSP1 {
            let output = dsp1(&mut system, data, command, input, expected.len());
            assert_eq!(output, expected, "comando {command:02x}");
        }
        // O último é o que segue de linha em linha até receber $8000.
        assert_eq!(system.read(status), 0x80);
        for byte in [0x00, 0x80].repeat(4) {
            system.write(data | 0x80_0000, byte);
        }
        assert_eq!(system.read(status), 0x84);
    }
}
