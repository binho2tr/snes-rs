//! Guardar e restaurar o estado.

use snes_core::{Cartridge, Console, StateError};

/// ROM que enche a WRAM com um contador, sem parar.
fn cartridge(map_mode: u8, chipset: u8, seed: u8) -> Cartridge {
    let mut rom = vec![0; 0x1_0000];
    // CLC; XCE; SEP #$20; laço: LDA contador; ADC #seed; STA contador; STA $2122; BRA laço
    let program =
        [0x18, 0xfb, 0xe2, 0x20, 0xa5, 0x10, 0x69, seed, 0x85, 0x10, 0x8d, 0x22, 0x21, 0x80, 0xf5];
    rom[..program.len()].copy_from_slice(&program);
    rom[0x7fc0..0x7fd5].fill(b'T');
    rom[0x7fd5] = map_mode;
    rom[0x7fd6] = chipset;
    rom[0x7fd8] = 1;
    rom[0x7fdc..0x7fe0].copy_from_slice(&[0xff, 0xff, 0, 0]);
    rom[0x7ffc..0x7ffe].copy_from_slice(&[0x00, 0x80]);
    Cartridge::load(&rom).unwrap()
}

fn run(console: &mut Console, frames: u32) {
    for _ in 0..frames {
        console.run_frame();
        console.system.apu.take_samples();
    }
}

#[test]
fn restaurar_continua_do_mesmo_ponto() {
    // Sem chip, SuperFX, SA-1, CX4, DSP-4 e DSP-1
    for (map_mode, chipset) in
        [(0x20, 0x02), (0x20, 0x15), (0x23, 0x35), (0x20, 0xf3), (0x30, 0x03), (0x20, 0x03)]
    {
        let mut original = Console::new(cartridge(map_mode, chipset, 3));
        run(&mut original, 5);
        let state = original.save_state();
        let mut restored = Console::new(cartridge(map_mode, chipset, 3));
        restored.load_state(&state).unwrap();
        assert!(restored.save_state() == state, "guardar de novo dá os mesmos bytes");
        run(&mut original, 5);
        run(&mut restored, 5);
        assert!(original.save_state() == restored.save_state(), "chip {chipset:02x}");
    }
}

#[test]
fn estado_que_nao_serve_e_recusado_sem_mudar_nada() {
    let mut console = Console::new(cartridge(0x20, 0x02, 3));
    run(&mut console, 2);
    let state = console.save_state();
    let mut other = Console::new(cartridge(0x20, 0x02, 4));
    assert_eq!(other.load_state(&state), Err(StateError::OtherGame));
    assert_eq!(console.load_state(b"qualquer outro arquivo"), Err(StateError::Unknown));
    assert_eq!(console.load_state(&state[..state.len() - 1]), Err(StateError::Damaged));
    let mut longer = state.clone();
    longer.push(0);
    assert_eq!(console.load_state(&longer), Err(StateError::Damaged));
    let mut newer = state.clone();
    newer[4] += 1;
    assert_eq!(console.load_state(&newer), Err(StateError::Version));
    assert!(console.save_state() == state);
}
