//! Composição da imagem: prioridades, sprites, janelas e mistura de cores.

use snes_core::ppu::WIDTH;
use snes_core::{Cartridge, Console};

const RED: u16 = 0x001f;
const GREEN: u16 = 0x03e0;
const BLUE: u16 = 0x7c00;
const WHITE: u16 = 0x7fff;

struct Scene(Console);

impl Scene {
    /// Console parado num laço, com a tela apagada: modo 1, fundo preto, paletas
    /// de BG1, BG2 e sprites com a cor 1 em vermelho, verde e azul.
    fn new() -> Self {
        let mut rom = vec![0; 0x8000];
        rom[..5].copy_from_slice(&[0x78, 0x18, 0xfb, 0x80, 0xfe]);
        rom[0x7fc0..0x7fd5].fill(b'T');
        rom[0x7fd5] = 0x20;
        rom[0x7fdc..0x7fe0].copy_from_slice(&[0xff, 0xff, 0, 0]);
        rom[0x7ffc..0x7ffe].copy_from_slice(&[0x00, 0x80]);
        let mut scene = Self(Console::new(Cartridge::load(&rom).unwrap()));
        scene.regs(&[(0x00, 0x80), (0x05, 1), (0x07, 0x10), (0x08, 0x14), (0x0b, 0x22)]);
        let ppu = &mut scene.0.system.ppu;
        for (index, color) in [(0x01, RED), (0x11, GREEN), (0x81, BLUE), (0xc1, WHITE)] {
            ppu.cgram[index * 2..][..2].copy_from_slice(&color.to_le_bytes());
        }
        // Tile 1 dos fundos (em $2000) e dos sprites (em $0000): cor 1 sólida.
        for base in [0x4000, 0x0000] {
            for row in 0..8 {
                ppu.vram[base + 0x20 + row * 2] = 0xff;
            }
        }
        // Sprites fora da tela.
        for sprite in 0..128 {
            ppu.oam[sprite * 4 + 1] = 0xf0;
        }
        scene
    }

    fn regs(&mut self, writes: &[(u16, u8)]) {
        use snes_core::Bus;
        for &(reg, value) in writes {
            self.0.system.write(0x2100 + u32::from(reg), value);
        }
    }

    /// Preenche o mapa inteiro de um fundo (0 = BG1, 1 = BG2).
    fn fill(&mut self, bg: usize, entry: u16) {
        let base = [0x2000, 0x2800][bg];
        for cell in self.0.system.ppu.vram[base..base + 0x800].chunks_mut(2) {
            cell.copy_from_slice(&entry.to_le_bytes());
        }
    }

    fn sprite(&mut self, index: usize, x: u8, y: u8, attributes: u8) {
        self.0.system.ppu.oam[index * 4..][..4].copy_from_slice(&[x, y, 1, attributes]);
    }

    /// Liga a tela, espera dois quadros e lê pontos na resolução de 256 x 224.
    fn show(&mut self, points: &[(usize, usize)]) -> Vec<u16> {
        self.regs(&[(0x00, 0x0f)]);
        self.0.run_frame();
        self.0.run_frame();
        let frame = self.0.system.ppu.frame();
        points.iter().map(|&(x, y)| frame[y * 2 * WIDTH + x * 2]).collect()
    }
}

#[test]
fn prioridade_entre_fundos_e_sprites() {
    // (prioridade do BG1, do BG2 e do sprite, resultado) no modo 1
    for (bg1, bg2, obj, expected) in [
        (0, 0, 0, RED),
        (0, 1, 0, GREEN),
        (1, 1, 2, RED),
        (0, 0, 2, BLUE),
        (0, 1, 2, GREEN),
        (1, 1, 3, BLUE),
    ] {
        let mut scene = Scene::new();
        scene.fill(0, 0x0001 | bg1 << 13);
        scene.fill(1, 0x0401 | bg2 << 13);
        scene.sprite(0, 100, 50, obj << 4);
        scene.regs(&[(0x2c, 0x13)]);
        assert_eq!(scene.show(&[(103, 53)]), [expected], "{bg1} {bg2} {obj}");
    }
}

#[test]
fn posicao_do_sprite_e_ordem_entre_eles() {
    let mut scene = Scene::new();
    scene.sprite(0, 100, 50, 0x00);
    scene.sprite(1, 104, 50, 0x38); // paleta 4, prioridade maior, índice maior
    scene.regs(&[(0x2c, 0x10)]);
    let points =
        [(99, 50), (100, 50), (107, 57), (108, 50), (111, 50), (112, 50), (100, 49), (100, 58)];
    assert_eq!(scene.show(&points), [0, BLUE, BLUE, WHITE, WHITE, 0, 0, 0]);
}

#[test]
fn sprite_parcialmente_fora_da_esquerda() {
    let mut scene = Scene::new();
    scene.sprite(0, 0xfc, 50, 0); // X = -4
    scene.0.system.ppu.oam[0x200] = 0x01;
    scene.regs(&[(0x2c, 0x10)]);
    assert_eq!(scene.show(&[(0, 50), (3, 50), (4, 50), (252, 50)]), [BLUE, BLUE, 0, 0]);
}

#[test]
fn limite_de_32_sprites_por_linha() {
    let mut scene = Scene::new();
    for i in 0..33 {
        scene.sprite(i, i as u8 * 7, 50, 0);
    }
    scene.regs(&[(0x2c, 0x10)]);
    assert_eq!(scene.show(&[(1, 50), (31 * 7 + 1, 50), (32 * 7 + 6, 50)]), [BLUE, BLUE, 0]);
}

#[test]
fn janela_esconde_o_fundo() {
    let mut scene = Scene::new();
    scene.fill(0, 0x0001);
    scene.regs(&[(0x2c, 0x01), (0x23, 0x02), (0x26, 50), (0x27, 99), (0x2e, 0x01)]);
    assert_eq!(scene.show(&[(49, 9), (50, 9), (99, 9), (100, 9)]), [RED, 0, 0, RED]);
}

#[test]
fn soma_com_a_tela_secundaria_e_metade() {
    let mut scene = Scene::new();
    scene.fill(0, 0x0001);
    scene.fill(1, 0x0401);
    scene.regs(&[(0x2c, 0x01), (0x2d, 0x02), (0x30, 0x02), (0x31, 0x01)]);
    assert_eq!(scene.show(&[(9, 9)]), [RED | GREEN]);
    scene.regs(&[(0x31, 0x41)]);
    assert_eq!(scene.show(&[(9, 9)]), [0x000f | 0x000f << 5]);
}

#[test]
fn cor_fixa_so_afeta_sprites_das_paletas_altas() {
    let mut scene = Scene::new();
    scene.sprite(0, 10, 50, 0x00);
    scene.sprite(1, 30, 50, 0x08); // paleta 4: branco
    scene.regs(&[(0x2c, 0x10), (0x31, 0x90), (0x32, 0xff)]);
    assert_eq!(scene.show(&[(12, 50), (32, 50)]), [BLUE, 0]);
}

#[test]
fn rolagem_e_espelhamento() {
    let mut scene = Scene::new();
    // Tile 1 com só o primeiro pixel aceso, na célula (0, 0) e espelhado na 1.
    let ppu = &mut scene.0.system.ppu;
    for row in 0..8 {
        ppu.vram[0x4020 + row * 2] = 0x80;
    }
    ppu.vram[0x2000..0x2004].copy_from_slice(&[0x01, 0x00, 0x01, 0x40]);
    scene.regs(&[(0x2c, 0x01), (0x0d, 0xfd), (0x0d, 0x03), (0x0e, 0xff), (0x0e, 0x03)]);
    // Rolagem horizontal de -3: a coluna 0 do mapa aparece em X = 3.
    assert_eq!(scene.show(&[(2, 0), (3, 0), (4, 0), (17, 0), (18, 0)]), [0, RED, 0, 0, RED]);
}

#[test]
fn brilho() {
    let mut scene = Scene::new();
    scene.fill(0, 0x0001);
    scene.regs(&[(0x2c, 0x01)]);
    assert_eq!(scene.show(&[(9, 9)]), [RED]);
    scene.regs(&[(0x00, 0x00)]);
    scene.0.run_frame();
    scene.0.run_frame();
    assert_eq!(scene.0.system.ppu.frame()[0], 0);
}
