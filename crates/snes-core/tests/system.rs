//! Barramento, relógio, DMA e mapa de memória, com programas montados à mão.

use snes_core::cartridge::{LoadError, Mapping};
use snes_core::disasm::disassemble;
use snes_core::io::button;
use snes_core::{Bus, Cartridge, Console, Region, System};

/// Preenche um cabeçalho com reset em $8000.
fn write_header(rom: &mut [u8], offset: usize, map_mode: u8, sram: u8, region: u8) {
    rom[offset..offset + 21].copy_from_slice(b"TESTE DO EMULADOR    ");
    rom[offset + 0x15] = map_mode;
    rom[offset + 0x17] = 0x08;
    rom[offset + 0x18] = sram;
    rom[offset + 0x19] = region;
    rom[offset + 0x1c..offset + 0x20].copy_from_slice(&[0xff, 0xff, 0x00, 0x00]);
    rom[offset + 0x2a..offset + 0x2c].copy_from_slice(&[0x00, 0x90]); // NMI: $9000
    rom[offset + 0x2e..offset + 0x30].copy_from_slice(&[0x00, 0xa0]); // IRQ: $A000
    rom[offset + 0x3c..offset + 0x3e].copy_from_slice(&[0x00, 0x80]);
}

/// ROM LoROM de 32 KB. O programa começa já em modo nativo, com A e X de 8 bits.
fn lorom(program: &[u8], region: u8) -> Vec<u8> {
    let mut rom = vec![0; 0x8000];
    write_header(&mut rom, 0x7fc0, 0x20, 0, region);
    rom[..3].copy_from_slice(&[0x78, 0x18, 0xfb]); // SEI; CLC; XCE
    rom[3..3 + program.len()].copy_from_slice(program);
    rom
}

fn console(program: &[u8]) -> Console {
    Console::new(Cartridge::load(&lorom(program, 1)).unwrap())
}

fn idle_system() -> System {
    System::new(Cartridge::load(&lorom(&[], 1)).unwrap())
}

/// `LDA #valor; STA endereço` para cada par.
fn writes(pairs: &[(u16, u8)]) -> Vec<u8> {
    pairs
        .iter()
        .flat_map(|&(addr, value)| {
            let [lo, hi] = addr.to_le_bytes();
            [0xa9, value, 0x8d, lo, hi]
        })
        .collect()
}

const LOOP: [u8; 2] = [0x80, 0xfe]; // BRA para si mesmo

fn run_until_loop(console: &mut Console) {
    for _ in 0..100_000 {
        let pc = console.cpu.pc;
        console.step();
        if console.cpu.pc == pc {
            return;
        }
    }
    panic!("o programa não chegou ao laço final");
}

// --- Cartucho --------------------------------------------------------------

#[test]
fn detecta_os_mapas_e_enderecos_da_rom() {
    let mut lo = vec![0; 0x10_0000];
    write_header(&mut lo, 0x7fc0, 0x20, 3, 1);
    lo[0] = 0x78;
    lo[0x1_8123] = 0x42; // banco $03
    let cart = Cartridge::load(&lo).unwrap();
    assert_eq!((cart.header.mapping, cart.header.sram_size), (Mapping::LoRom, 0x2000));
    let system = System::new(cart);
    assert_eq!(system.peek(0x03_8123), 0x42);
    assert_eq!(system.peek(0x83_8123), 0x42);

    let mut hi = vec![0; 0x10_0000];
    write_header(&mut hi, 0xffc0, 0x31, 0, 2);
    hi[0x8000] = 0x78;
    hi[0x3_1234] = 0x43;
    hi[0x3_9234] = 0x44;
    let cart = Cartridge::load(&hi).unwrap();
    assert_eq!((cart.header.mapping, cart.header.region), (Mapping::HiRom, Region::Pal));
    assert!(cart.header.fast_rom);
    let system = System::new(cart);
    assert_eq!((system.peek(0xc3_1234), system.peek(0x43_1234)), (0x43, 0x43));
    assert_eq!(system.peek(0x03_9234), 0x44);

    let mut ex = vec![0; 0x60_0000];
    write_header(&mut ex, 0x40_ffc0, 0x35, 0, 1);
    ex[0x40_8000] = 0x78;
    ex[0x01_0000] = 0x45;
    ex[0x41_0000] = 0x46;
    let cart = Cartridge::load(&ex).unwrap();
    assert_eq!(cart.header.mapping, Mapping::ExHiRom);
    let system = System::new(cart);
    assert_eq!((system.peek(0xc1_0000), system.peek(0x41_0000)), (0x45, 0x46));
    assert_eq!(system.peek(0x00_8000), 0x78);
}

#[test]
fn remove_o_cabecalho_do_copiador() {
    let mut file = vec![0xee; 512];
    file.extend(lorom(&LOOP, 1));
    let system = System::new(Cartridge::load(&file).unwrap());
    assert_eq!(system.peek(0x00_8000), 0x78);
}

#[test]
fn corta_sobras_de_um_dump_do_super_wild_card() {
    let mut file = vec![0; 512];
    file[0] = 4; // 4 blocos de 8 KB
    file[8..11].copy_from_slice(&[0xaa, 0xbb, 0x04]);
    file.extend(lorom(&LOOP, 1));
    file.extend([0xee; 691]);
    let system = System::new(Cartridge::load(&file).unwrap());
    assert_eq!((system.peek(0x00_8000), system.peek(0x01_8000)), (0x78, 0x78));
}

#[test]
fn remonta_hirom_intercalado() {
    let mut rom = vec![0; 0x4_0000];
    write_header(&mut rom, 0xffc0, 0x21, 0, 1);
    rom[0x8000] = 0x78;
    rom[0x1_0000] = 0x11;
    rom[0x3_8000] = 0x22;
    let halves = |odd: usize| rom.chunks(0x8000).skip(odd).step_by(2).collect::<Vec<_>>().concat();
    let interleaved = [halves(1), halves(0)].concat();
    let cart = Cartridge::load(&interleaved).unwrap();
    assert_eq!(cart.header.mapping, Mapping::HiRom);
    let system = System::new(cart);
    assert_eq!((system.peek(0xc1_0000), system.peek(0x03_8000)), (0x11, 0x22));
}

#[test]
fn lorom_estendido() {
    let mut rom = vec![0; 0x60_0000];
    for base in [0, 0x40_0000] {
        write_header(&mut rom, base + 0x7fc0, 0x30, 0, 1);
        rom[base] = 0x78;
    }
    rom[0x01_8000] = 0x51; // banco $83
    rom[0x41_8000] = 0x52; // banco $03
    let cart = Cartridge::load(&rom).unwrap();
    assert_eq!(cart.header.mapping, Mapping::ExLoRom);
    let system = System::new(cart);
    assert_eq!((system.peek(0x83_8000), system.peek(0x03_8000)), (0x51, 0x52));
}

#[test]
fn espelha_rom_de_tamanho_irregular() {
    // 1,5 MB: os últimos 512 KB aparecem duas vezes.
    let mut rom = vec![0; 0x18_0000];
    write_header(&mut rom, 0xffc0, 0x21, 0, 1);
    rom[0x8000] = 0x78;
    rom[0x10_0010] = 0x99;
    let system = System::new(Cartridge::load(&rom).unwrap());
    assert_eq!((system.peek(0xd0_0010), system.peek(0xd8_0010)), (0x99, 0x99));
}

#[test]
fn recusa_arquivos_que_nao_sao_rom() {
    assert_eq!(Cartridge::load(&[0; 100]).err(), Some(LoadError::TooSmall));
    assert_eq!(Cartridge::load(&vec![0; 0x8000]).err(), Some(LoadError::NoHeader));
}

#[test]
fn sram_no_lorom_e_no_hirom() {
    for (header, mode, code, addr, mirror) in
        [(0x7fc0, 0x20, 0, 0x70_0005, 0xf0_2005), (0xffc0, 0x21, 0x8000, 0x20_6005, 0xa1_6005)]
    {
        let mut rom = vec![0; 0x2_0000];
        write_header(&mut rom, header, mode, 3, 1);
        rom[code] = 0x78;
        let mut system = System::new(Cartridge::load(&rom).unwrap());
        system.write(addr, 0x5a);
        assert_eq!(system.read(mirror), 0x5a);
        assert_eq!(system.cart.sram()[5], 0x5a);
    }
}

// --- Relógio ---------------------------------------------------------------

#[test]
fn custo_de_cada_regiao() {
    let mut system = idle_system();
    let mut cost = |addr| {
        let start = system.clock;
        system.read(addr);
        system.clock - start
    };
    assert_eq!(cost(0x00_0000), 8, "WRAM");
    assert_eq!(cost(0x7e_0000), 8, "WRAM");
    assert_eq!(cost(0x00_2140), 6, "barramento B");
    assert_eq!(cost(0x00_4016), 12, "controles");
    assert_eq!(cost(0x00_4210), 6, "registradores");
    assert_eq!(cost(0x80_8000), 8, "ROM lenta");
    system.write(0x00_420d, 1);
    let start = system.clock;
    system.read(0x80_8000);
    system.read(0x00_8000);
    assert_eq!(system.clock - start, 6 + 8, "FastROM só vale a partir do banco $80");
}

#[test]
fn duracao_do_quadro() {
    for (region, frame) in [(1, 262 * 1364), (2, 312 * 1364)] {
        let mut console = Console::new(Cartridge::load(&lorom(&LOOP, region)).unwrap());
        console.run_frame();
        let start = console.system.clock;
        for _ in 0..100 {
            console.run_frame();
        }
        // No NTSC, uma linha a cada dois quadros tem 4 clocks a menos.
        let short = if region == 1 { 50 * 4 } else { 0 };
        let elapsed = (console.system.clock - start) as i64;
        assert!((elapsed - (100 * frame - short)).abs() < 40, "região {region}: {elapsed}");
    }
}

#[test]
fn nmi_uma_vez_por_quadro() {
    let mut program = writes(&[(0x0010, 0), (0x4200, 0x80)]);
    program.extend(LOOP);
    let mut rom = lorom(&program, 1);
    rom[0x1000..0x1006].copy_from_slice(&[0xe6, 0x10, 0xad, 0x10, 0x42, 0x40]); // INC $10; LDA $4210; RTI
    let mut console = Console::new(Cartridge::load(&rom).unwrap());
    for _ in 0..11 {
        console.run_frame();
    }
    assert_eq!(console.system.wram[0x10], 10);
}

#[test]
fn irq_na_posicao_programada() {
    // IRQ em H = 100, V = 50; o handler congela os contadores e para.
    let mut program =
        writes(&[(0x4207, 100), (0x4208, 0), (0x4209, 50), (0x420a, 0), (0x4200, 0x30)]);
    program.extend([0x58, 0xcb]); // CLI; WAI
    let mut rom = lorom(&program, 1);
    rom[0x2000..0x2006].copy_from_slice(&[0xad, 0x37, 0x21, 0xdb, 0, 0]); // LDA $2137; STP
    let mut console = Console::new(Cartridge::load(&rom).unwrap());
    console.run_frame();
    let h = console.system.read(0x213c);
    let v = console.system.read(0x213d);
    assert_eq!(v, 50);
    // A entrada da IRQ e a leitura levam umas dezenas de pontos.
    assert!((110..150).contains(&h), "H = {h}");
}

#[test]
fn leitura_automatica_dos_controles() {
    let mut program = writes(&[(0x4200, 0x01)]);
    program.extend(LOOP);
    let mut console = console(&program);
    console.system.set_pad(0, button::START | button::A);
    console.run_frame();
    console.step();
    while console.system.read(0x4212) & 1 != 0 {}
    for _ in 0..20 {
        console.system.read(0x4212);
    }
    while console.system.read(0x4212) & 1 != 0 {}
    let pad = u16::from_le_bytes([console.system.read(0x4218), console.system.read(0x4219)]);
    assert_eq!(pad, button::START | button::A);
}

#[test]
fn leitura_serial_dos_controles() {
    let mut system = idle_system();
    system.set_pad(0, button::B | button::RIGHT);
    system.write(0x4016, 1);
    system.write(0x4016, 0);
    let bits = (0..16).fold(0, |bits, _| bits << 1 | u16::from(system.read(0x4016) & 1));
    assert_eq!(bits, button::B | button::RIGHT);
    assert_eq!(system.read(0x4016) & 1, 1);
}

// --- Multiplicação e divisão -----------------------------------------------

#[test]
fn multiplicacao_e_divisao() {
    let mut system = idle_system();
    let word =
        |system: &mut System, addr| u16::from_le_bytes([system.read(addr), system.read(addr + 1)]);
    for (a, b) in [(0u8, 0u8), (3, 7), (255, 255), (200, 129)] {
        system.write(0x4202, a);
        system.write(0x4203, b);
        (0..8).for_each(|_| system.idle());
        assert_eq!(word(&mut system, 0x4216), u16::from(a) * u16::from(b));
    }
    for (a, b) in [(1000u16, 7u8), (65535, 255), (5, 10), (1234, 0)] {
        let [lo, hi] = a.to_le_bytes();
        system.write(0x4204, lo);
        system.write(0x4205, hi);
        system.write(0x4206, b);
        (0..16).for_each(|_| system.idle());
        let expected = if b == 0 { (0xffff, a) } else { (a / u16::from(b), a % u16::from(b)) };
        assert_eq!((word(&mut system, 0x4214), word(&mut system, 0x4216)), expected);
    }
}

// --- DMA e HDMA ------------------------------------------------------------

#[test]
fn dma_para_a_vram_com_o_tempo_certo() {
    let setup = [
        (0x2100, 0x80),
        (0x2115, 0x80),
        (0x2116, 0x00),
        (0x2117, 0x10),
        (0x4300, 0x01),
        (0x4301, 0x18),
        (0x4302, 0x00),
        (0x4303, 0x90),
        (0x4304, 0x00),
        (0x4305, 0x00),
        (0x4306, 0x04),
    ];
    let mut program = writes(&setup);
    program.extend(writes(&[(0x420b, 0x01)]));
    program.extend(LOOP);
    let mut rom = lorom(&program, 1);
    for i in 0..0x400 {
        rom[0x1000 + i] = (i * 7) as u8;
    }
    let mut console = Console::new(Cartridge::load(&rom).unwrap());
    run_until_loop(&mut console);
    let expected: Vec<u8> = (0..0x400).map(|i| (i * 7) as u8).collect();
    assert_eq!(console.system.ppu.vram[0x2000..0x2400], expected);
    // Fim da transferência: origem avançada e contador em zero.
    let regs: Vec<u8> = (0x4302..=0x4306).map(|r| console.system.read(r)).collect();
    assert_eq!(regs, [0x00, 0x94, 0x00, 0x00, 0x00]);

    // 8 clocks por byte, 8 de preparo, 8 do canal e o alinhamento.
    let mut system = console.system;
    system.write(0x4305, 0x10);
    system.write(0x420b, 0x01);
    system.idle();
    let start = system.clock;
    system.idle();
    let cost = system.clock - start;
    assert!((16 * 8 + 16..=16 * 8 + 16 + 8 + 8 + 6 + 40).contains(&cost), "{cost} clocks");
}

#[test]
fn dma_le_da_vram_e_escreve_na_wram() {
    let mut system = idle_system();
    system.ppu.vram[..4].copy_from_slice(&[1, 2, 3, 4]);
    for (addr, value) in [
        (0x2115, 0x80),
        (0x2116, 0),
        (0x2117, 0),
        (0x4300, 0x81),
        (0x4301, 0x39),
        (0x4302, 0x00),
        (0x4303, 0x20),
        (0x4304, 0x7f),
        (0x4305, 6),
        (0x4306, 0),
        (0x420b, 1),
    ] {
        system.write(addr, value);
    }
    system.idle();
    system.idle();
    // A primeira palavra sai repetida: é o latch de leitura da VRAM.
    assert_eq!(system.wram[0x1_2000..0x1_2006], [1, 2, 1, 2, 3, 4]);
}

/// Valor de `$2100` durante cada linha visível, com a tabela em $9000.
fn brightness_per_line(control: u8, table: &[u8], data: &[u8]) -> Vec<u8> {
    let mut program = writes(&[
        (0x2100, 0x00),
        (0x4300, control),
        (0x4301, 0x00),
        (0x4302, 0x00),
        (0x4303, 0x90),
        (0x4304, 0x00),
        (0x4307, 0x00),
        (0x420c, 0x01),
    ]);
    program.extend(LOOP);
    let mut rom = lorom(&program, 1);
    rom[0x1000..0x1000 + table.len()].copy_from_slice(table);
    rom[0x1800..0x1800 + data.len()].copy_from_slice(data);
    let mut console = Console::new(Cartridge::load(&rom).unwrap());
    console.run_frame();
    let mut lines = vec![0; 225];
    while console.system.line != 0 {
        console.step();
    }
    while console.system.line < 224 {
        console.step();
        if (100..200).contains(&console.system.dot()) {
            lines[usize::from(console.system.line)] = console.system.ppu.regs[0];
        }
    }
    lines
}

#[test]
fn hdma_direto_com_e_sem_repeticao() {
    // 10 linhas com 1; depois 3 linhas com um valor novo em cada; fim.
    let lines = brightness_per_line(0x00, &[10, 1, 0x83, 2, 3, 4, 0], &[]);
    assert_eq!(lines[1..=14], [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 3, 4, 4]);
    assert_eq!(lines[200], 4);
}

#[test]
fn hdma_indireto() {
    let lines = brightness_per_line(0x40, &[2, 0x00, 0x98, 0x82, 0x01, 0x98, 0], &[9, 5, 6]);
    assert_eq!(lines[1..=5], [9, 9, 5, 6, 6]);
}

// --- Portas ----------------------------------------------------------------

#[test]
fn porta_da_wram() {
    let mut system = idle_system();
    for (addr, value) in [(0x2181, 0xff), (0x2182, 0xff), (0x2183, 0x01), (0x2180, 7), (0x2180, 8)]
    {
        system.write(addr, value);
    }
    assert_eq!((system.wram[0x1_ffff], system.wram[0]), (7, 8));
}

#[test]
fn multiplicador_da_ppu() {
    let mut system = idle_system();
    // -1000 * -3
    for (addr, value) in [(0x211b, 0x18), (0x211b, 0xfc), (0x211c, 0), (0x211c, 0xfd)] {
        system.write(addr, value);
    }
    let result = [0x2134, 0x2135, 0x2136].map(|addr| system.read(addr));
    assert_eq!(result, [0xb8, 0x0b, 0x00]);
}

/// Repete uma leitura, deixando o tempo passar, até ela dar o valor esperado.
fn wait_for(system: &mut System, addr: u32, value: u8) {
    for _ in 0..200_000 {
        if system.read(addr) == value {
            return;
        }
    }
    panic!("${addr:04X} nunca chegou a {value:02X}");
}

/// Envia um programa ao SPC700 pelo protocolo do boot e o executa em $0200.
fn upload(system: &mut System, program: &[u8]) {
    wait_for(system, 0x2140, 0xaa);
    wait_for(system, 0x2141, 0xbb);
    system.write(0x2142, 0x00);
    system.write(0x2143, 0x02);
    system.write(0x2141, 1);
    system.write(0x2140, 0xcc);
    wait_for(system, 0x2140, 0xcc);
    for (i, &byte) in program.iter().enumerate() {
        system.write(0x2141, byte);
        system.write(0x2140, i as u8);
        wait_for(system, 0x2140, i as u8);
    }
    let kick = (program.len() as u8).wrapping_add(1) | 1;
    system.write(0x2142, 0x00);
    system.write(0x2143, 0x02);
    system.write(0x2141, 0);
    system.write(0x2140, kick);
    wait_for(system, 0x2140, kick);
}

#[test]
fn envio_e_execucao_de_um_programa_de_som() {
    let mut system = idle_system();
    // MOV A,$F5; INC A; MOV $F6,A; BRA início. Mais de 256 bytes cruzam a página.
    let mut program = vec![0xe4, 0xf5, 0xbc, 0xc4, 0xf6, 0x2f, 0xf9];
    program.resize(300, 0x77);
    upload(&mut system, &program);
    assert_eq!(system.apu.ram()[0x200..0x200 + 300], program);
    system.write(0x2141, 0x41);
    wait_for(&mut system, 0x2142, 0x42);
}

/// Alguns jogos voltam ao boot em $FFC9, sem passar pelo início, para enviar
/// outro programa.
#[test]
fn segundo_envio_a_partir_do_meio_do_boot() {
    let mut system = idle_system();
    // MOV X,#$55; MOV $F1,#$80; JMP $FFC9
    upload(&mut system, &[0xcd, 0x55, 0x8f, 0x80, 0xf1, 0x5f, 0xc9, 0xff]);
    // MOV $F6,X; MOV $F7,A; BRA para si mesmo
    system.write(0x2140, 0);
    upload(&mut system, &[0xd8, 0xf6, 0xc4, 0xf7, 0x2f, 0xfe]);
    wait_for(&mut system, 0x2142, 0);
    assert_eq!(system.read(0x2143), 0, "o programa começa com os registradores em zero");
}

#[test]
fn timer_do_spc700() {
    let mut system = idle_system();
    // Timer 0 a cada 80 passos de 8 kHz (10 ms); soma a saída em $F6.
    #[rustfmt::skip]
    let program = [
        0x8f, 80, 0xfa,   // MOV $FA,#80
        0x8f, 0x01, 0xf1, // MOV $F1,#1
        0xe8, 0x00,       // MOV A,#0
        0x60,             // CLRC
        0x84, 0xfd,       // ADC A,$FD
        0xc4, 0xf6,       // MOV $F6,A
        0x2f, 0xf9,       // BRA -7
    ];
    upload(&mut system, &program);
    let read = |system: &mut System| system.read(0x2142);
    let first = read(&mut system);
    let start = system.clock;
    while system.clock - start < 21_477_272 {
        system.idle();
    }
    let ticks = read(&mut system).wrapping_sub(first);
    assert!((99..=101).contains(&ticks), "{ticks} em um segundo");
}

#[test]
fn taxa_de_amostras() {
    let mut console = console(&LOOP);
    for _ in 0..60 {
        console.run_frame();
    }
    let samples = console.system.apu.take_samples().len();
    let expected = (console.system.clock * 32040 / 21_477_272) as usize;
    assert!(samples.abs_diff(expected) <= 1, "{samples} de {expected}");
}

// --- Disassembler ----------------------------------------------------------

/// O tamanho informado precisa bater com o quanto a CPU avança o PC.
#[test]
fn tamanhos_do_disassembler_batem_com_a_cpu() {
    // Saltos, retornos, interrupções e cópias de bloco mudam o PC de outro jeito.
    let jumps = [
        0x00, 0x02, 0x10, 0x20, 0x22, 0x30, 0x40, 0x44, 0x4c, 0x50, 0x54, 0x5c, 0x60, 0x6b, 0x6c,
        0x70, 0x7c, 0x80, 0x82, 0x90, 0xb0, 0xd0, 0xdc, 0xf0, 0xfc,
    ];
    for opcode in (0..=255u8).filter(|op| !jumps.contains(op)) {
        for p in [0x00, 0x10, 0x20, 0x30] {
            let mut console = console(&[]);
            console.system.wram[0x100..0x104].copy_from_slice(&[opcode, 0, 0, 0]);
            (console.cpu.pc, console.cpu.e, console.cpu.p) = (0x100, false, p | 0x04);
            console.step();
            let (text, size) = disassemble([opcode, 0, 0, 0], 0x100, p & 0x20 != 0, p & 0x10 != 0);
            assert_eq!(console.cpu.pc - 0x100, size, "{text} com P = {p:02x}");
        }
    }
}
