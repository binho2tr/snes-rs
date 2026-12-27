//! Desenho da tela.
//!
//! Cada linha é composta em trechos: antes de um registrador mudar no meio da
//! linha, `catch_up` desenha até ali com o estado antigo.

use super::{Beam, Ppu};
use crate::state::state;

pub const WIDTH: usize = 512;
pub const MAX_HEIGHT: usize = 478;

const BACKDROP: u8 = 5;
/// Sprites das paletas 0 a 3 não participam da mistura de cores.
const OBJ_NO_MATH: u8 = 6;
const OBJ: usize = 4;
const COLOR_WINDOW: usize = 5;

/// Pixel mais à frente em cada coluna de uma das duas telas.
#[derive(Clone)]
pub(super) struct Screen {
    color: [u16; 256],
    /// 0 é o fundo; quanto maior, mais à frente.
    depth: [u8; 256],
    layer: [u8; 256],
}

impl Screen {
    pub(super) const fn new() -> Self {
        Self { color: [0; 256], depth: [0; 256], layer: [BACKDROP; 256] }
    }

    #[inline(always)]
    fn plot(&mut self, x: usize, depth: u8, color: u16, layer: u8) {
        if depth > self.depth[x] {
            self.depth[x] = depth;
            self.color[x] = color;
            self.layer[x] = layer;
        }
    }
}

/// Estado da linha em andamento.
#[derive(Clone)]
pub(super) struct Line {
    number: u16,
    /// Próxima coluna a desenhar; 256 quando a linha acabou.
    next_x: usize,
    field: bool,
    mosaic_y: u16,
    main: Screen,
    sub: Screen,
    /// Por coluna, um bit para cada camada coberta por janela.
    windows: [u8; 256],
    obj_color: [u8; 256],
    obj_priority: [u8; 256],
}

impl Line {
    pub(super) const fn new() -> Self {
        Self {
            number: 0,
            next_x: 256,
            field: false,
            mosaic_y: 0,
            main: Screen::new(),
            sub: Screen::new(),
            windows: [0; 256],
            obj_color: [0; 256],
            obj_priority: [0; 256],
        }
    }
}

/// Bits por pixel de cada fundo, por modo.
const DEPTHS: [[u8; 4]; 8] = [
    [2, 2, 2, 2],
    [4, 4, 2, 0],
    [4, 4, 0, 0],
    [8, 4, 0, 0],
    [8, 2, 0, 0],
    [4, 2, 0, 0],
    [4, 0, 0, 0],
    [8, 0, 0, 0],
];

/// Profundidade de cada fundo (prioridade 0 e 1) e das 4 prioridades de sprite.
struct Order {
    bg: [[u8; 2]; 4],
    obj: [u8; 4],
}

fn order(mode: u8, bg3_on_top: bool) -> Order {
    match mode {
        0 => Order { bg: [[8, 11], [7, 10], [2, 5], [1, 4]], obj: [3, 6, 9, 12] },
        1 => Order {
            bg: [[6, 9], [5, 8], [1, if bg3_on_top { 11 } else { 3 }], [0, 0]],
            obj: [2, 4, 7, 10],
        },
        7 => Order { bg: [[3, 3], [1, 5], [0, 0], [0, 0]], obj: [2, 4, 6, 7] },
        _ => Order { bg: [[3, 7], [1, 5], [0, 0], [0, 0]], obj: [2, 4, 6, 8] },
    }
}

/// Uma coluna de 8 pixels de um fundo, já decodificada. Nos modos de alta
/// resolução são 16 meios pixels.
#[derive(Clone, Copy, Default)]
struct TileRow {
    pixels: [u8; 16],
    palette: u8,
    priority: usize,
}

impl Ppu {
    /// Imagem do último quadro, em BGR de 15 bits. Cada linha tem `WIDTH`
    /// pixels e a altura é dada por `height`.
    pub fn frame(&self) -> &[u16] {
        &self.output[..WIDTH * self.height()]
    }

    /// 448 linhas, ou 478 com overscan. Sem interlace, cada uma vale por duas.
    pub fn height(&self) -> usize {
        (usize::from(self.vblank_line()) - 1) * 2
    }

    pub(crate) fn begin_line(&mut self, beam: Beam) {
        if beam.line == 0 {
            self.obj_overflow = 0;
        }
        if beam.vblank || beam.line == 0 {
            self.line.next_x = 256;
            return;
        }
        self.line.number = beam.line;
        self.line.next_x = 0;
        self.line.field = beam.field;
        let mosaic = u16::from(self.regs[0x06] >> 4) + 1;
        if (beam.line - 1).is_multiple_of(mosaic) {
            self.line.mosaic_y = beam.line;
        }
        self.line.obj_color = [0; 256];
        if !self.forced_blank() {
            self.evaluate_sprites();
        }
    }

    /// Desenha até a coluna `end`, exclusive.
    pub(crate) fn catch_up(&mut self, end: usize) {
        let start = self.line.next_x;
        if start >= end {
            return;
        }
        self.line.next_x = end;
        self.render(start, end);
        if end == 256 {
            self.duplicate_line();
        }
    }

    fn output_row(&self) -> usize {
        let row = usize::from(self.line.number - 1) * 2;
        row + usize::from(self.interlace() && self.line.field)
    }

    /// Sem interlace, a linha vale para os dois campos.
    fn duplicate_line(&mut self) {
        if !self.interlace() {
            let start = self.output_row() * WIDTH;
            self.output.copy_within(start..start + WIDTH, start + WIDTH);
        }
    }

    fn render(&mut self, start: usize, end: usize) {
        let row = self.output_row() * WIDTH;
        if self.forced_blank() {
            self.output[row + start * 2..row + end * 2].fill(0);
            return;
        }
        self.compute_windows(start, end);
        let backdrop = self.color(0);
        self.line.main.depth[start..end].fill(0);
        self.line.main.layer[start..end].fill(BACKDROP);
        self.line.main.color[start..end].fill(backdrop);
        self.line.sub.depth[start..end].fill(0);
        self.line.sub.layer[start..end].fill(BACKDROP);
        // `blend` usa a cor fixa onde esta tela está vazia; a cor de fundo só
        // aparece quando ela é mostrada, nos meios pixels.
        self.line.sub.color[start..end].fill(backdrop);

        let mode = self.regs[0x05] & 7;
        let order = order(mode, self.regs[0x05] & 0x08 != 0);
        let enabled = self.regs[0x2c] | self.regs[0x2d];
        if mode == 7 {
            if enabled & 3 != 0 {
                self.render_mode7(start, end, &order);
            }
        } else {
            for (bg, &bpp) in DEPTHS[usize::from(mode)].iter().enumerate() {
                if bpp != 0 && enabled & 1 << bg != 0 {
                    self.render_background(bg, bpp, mode, order.bg[bg], start, end);
                }
            }
        }
        if enabled & 1 << OBJ != 0 {
            for x in start..end {
                let index = self.line.obj_color[x];
                if index != 0 {
                    let depth = order.obj[usize::from(self.line.obj_priority[x])];
                    let layer = if index >= 0xc0 { OBJ as u8 } else { OBJ_NO_MATH };
                    self.plot(OBJ, x, depth, self.color(index), layer);
                }
            }
        }
        self.compose(row, start, end, matches!(mode, 5 | 6));
    }

    /// Põe o pixel nas telas em que a camada está ligada e fora de janela.
    #[inline(always)]
    fn plot(&mut self, layer: usize, x: usize, depth: u8, color: u16, tag: u8) {
        self.plot_on(layer, x, depth, color, tag, true);
        self.plot_on(layer, x, depth, color, tag, false);
    }

    #[inline(always)]
    fn plot_on(&mut self, layer: usize, x: usize, depth: u8, color: u16, tag: u8, main: bool) {
        let bit = 1 << layer;
        let (enable, window) = if main { (0x2c, 0x2e) } else { (0x2d, 0x2f) };
        let hidden = self.regs[window] & self.line.windows[x];
        if self.regs[enable] & !hidden & bit != 0 {
            let screen = if main { &mut self.line.main } else { &mut self.line.sub };
            screen.plot(x, depth, color, tag);
        }
    }

    // --- Janelas ----------------------------------------------------------

    fn compute_windows(&mut self, start: usize, end: usize) {
        self.line.windows[start..end].fill(0);
        let selects = u32::from(self.regs[0x23])
            | u32::from(self.regs[0x24]) << 8
            | u32::from(self.regs[0x25]) << 16;
        let logic = u16::from_le_bytes([self.regs[0x2a], self.regs[0x2b]]);
        let [left1, right1, left2, right2] =
            [0x26, 0x27, 0x28, 0x29].map(|reg| usize::from(self.regs[reg]));
        for layer in 0..6 {
            let select = selects >> (layer * 4) & 0xf;
            let (use1, use2) = (select & 2 != 0, select & 8 != 0);
            if !use1 && !use2 {
                continue;
            }
            let (invert1, invert2) = (select & 1 != 0, select & 4 != 0);
            let operation = logic >> (layer * 2) & 3;
            for (x, covered) in self.line.windows.iter_mut().enumerate().take(end).skip(start) {
                let in1 = (left1 <= x && x <= right1) != invert1;
                let in2 = (left2 <= x && x <= right2) != invert2;
                let inside = match (use1, use2, operation) {
                    (true, false, _) => in1,
                    (false, _, _) => in2,
                    (_, _, 0) => in1 | in2,
                    (_, _, 1) => in1 & in2,
                    (_, _, 2) => in1 ^ in2,
                    _ => in1 == in2,
                };
                *covered |= u8::from(inside) << layer;
            }
        }
    }

    // --- Fundos -----------------------------------------------------------

    fn render_background(
        &mut self,
        bg: usize,
        bpp: u8,
        mode: u8,
        depth: [u8; 2],
        start: usize,
        end: usize,
    ) {
        let hires = matches!(mode, 5 | 6);
        let mosaic = self.mosaic_size(bg);
        let line = if mosaic > 1 { self.line.mosaic_y } else { self.line.number };
        let line =
            if hires && self.interlace() { line * 2 + u16::from(self.line.field) } else { line };
        let direct = bpp == 8 && self.regs[0x30] & 1 != 0;
        let palette_base = if mode == 0 { bg as u8 * 0x20 } else { 0 };
        let fine_x = usize::from(self.bg_hofs[bg] & 7);

        let mut column = usize::MAX;
        let mut tile = TileRow::default();
        for x in start..end {
            let shifted = x - x % mosaic + fine_x;
            if shifted >> 3 != column {
                column = shifted >> 3;
                tile = self.fetch_tile_row(bg, bpp, mode, column as u16, line);
            }
            let color_of = |ppu: &Self, pixel: u8| {
                if direct {
                    direct_color(pixel, tile.palette)
                } else {
                    let palette = if bpp == 8 { 0 } else { tile.palette << bpp };
                    ppu.color(palette_base.wrapping_add(palette).wrapping_add(pixel))
                }
            };
            let fine = shifted & 7;
            let z = depth[tile.priority];
            if hires {
                // Os meios pixels pares vão para a tela secundária.
                let (even, odd) = (tile.pixels[fine * 2], tile.pixels[fine * 2 + 1]);
                if even != 0 {
                    self.plot_on(bg, x, z, color_of(self, even), bg as u8, false);
                }
                if odd != 0 {
                    self.plot_on(bg, x, z, color_of(self, odd), bg as u8, true);
                }
            } else if tile.pixels[fine] != 0 {
                self.plot(bg, x, z, color_of(self, tile.pixels[fine]), bg as u8);
            }
        }
    }

    fn mosaic_size(&self, bg: usize) -> usize {
        let on = self.regs[0x06] & 1 << bg != 0;
        if on { usize::from(self.regs[0x06] >> 4) + 1 } else { 1 }
    }

    /// Busca os pixels da coluna `column` (de 8 em 8, a partir da borda) na
    /// linha `line` de um fundo.
    fn fetch_tile_row(&self, bg: usize, bpp: u8, mode: u8, column: u16, line: u16) -> TileRow {
        let hires = matches!(mode, 5 | 6);
        let large = self.regs[0x05] & 0x10 << bg != 0;
        let mut h = (column << 3).wrapping_add(self.bg_hofs[bg] & !7);
        let mut v = line.wrapping_add(self.bg_vofs[bg]);
        if matches!(mode, 2 | 4 | 6) && column > 0 {
            self.apply_tile_offsets(bg, mode, column, line, &mut h, &mut v);
        }

        let wide = large || hires;
        // Em alta resolução, 16 meios pixels ocupam 8 colunas da tela.
        let tile_x = if large && !hires { h >> 4 } else { h >> 3 };
        let tile_y = if large { v >> 4 } else { v >> 3 };
        let entry = self.map_entry(bg, tile_x, tile_y);
        let (flip_h, flip_v) = (entry & 0x4000 != 0, entry & 0x8000 != 0);
        let mut character = entry & 0x3ff;
        if large && (v & 8 != 0) != flip_v {
            character += 16;
        }
        let row = if flip_v { 7 - (v & 7) } else { v & 7 };

        let nibble = self.regs[0x0b + bg / 2] >> (bg % 2 * 4) & 0xf;
        let base = u16::from(nibble) << 12;
        let decode = |character: u16, out: &mut [u8]| {
            let addr = base
                .wrapping_add((character & 0x3ff).wrapping_mul(u16::from(bpp) * 4))
                .wrapping_add(row);
            self.decode_row(addr, bpp, flip_h, out);
        };
        let mut tile = TileRow {
            palette: (entry >> 10 & 7) as u8,
            priority: usize::from(entry >> 13 & 1),
            ..TileRow::default()
        };
        if hires {
            let second = u16::from(flip_h);
            decode(character + second, &mut tile.pixels[..8]);
            decode(character + 1 - second, &mut tile.pixels[8..]);
        } else {
            let right_half = wide && (h & 8 != 0) != flip_h;
            decode(character + u16::from(right_half), &mut tile.pixels[..8]);
        }
        tile
    }

    /// Modos 2, 4 e 6: o BG3 traz uma rolagem própria para cada coluna.
    fn apply_tile_offsets(
        &self,
        bg: usize,
        mode: u8,
        column: u16,
        line: u16,
        h: &mut u16,
        v: &mut u16,
    ) {
        let valid = 0x2000 << bg;
        let lookup = |row: u16| {
            let x = (self.bg_hofs[2] >> 3).wrapping_add(column - 1);
            self.map_entry(2, x, self.bg_vofs[2].wrapping_add(row) >> 3)
        };
        let horizontal = |entry: u16| (column << 3).wrapping_add(entry & 0x3f8);
        let first = lookup(0);
        if mode == 4 {
            if first & valid != 0 {
                if first & 0x8000 != 0 {
                    *v = line.wrapping_add(first & 0x3ff);
                } else {
                    *h = horizontal(first);
                }
            }
            return;
        }
        if first & valid != 0 {
            *h = horizontal(first);
        }
        let second = lookup(8);
        if second & valid != 0 {
            *v = line.wrapping_add(second & 0x3ff);
        }
    }

    #[inline]
    fn map_entry(&self, bg: usize, tile_x: u16, tile_y: u16) -> u16 {
        let select = self.regs[0x07 + bg];
        let mut addr = u16::from(select & 0xfc) << 8 | (tile_y & 31) << 5 | tile_x & 31;
        if select & 1 != 0 && tile_x & 32 != 0 {
            addr = addr.wrapping_add(0x400);
        }
        if select & 2 != 0 && tile_y & 32 != 0 {
            addr = addr.wrapping_add(if select & 1 != 0 { 0x800 } else { 0x400 });
        }
        self.vram_word(addr)
    }

    #[inline(always)]
    fn vram_word(&self, addr: u16) -> u16 {
        let i = usize::from(addr & 0x7fff) * 2;
        u16::from_le_bytes([self.vram[i], self.vram[i + 1]])
    }

    /// Converte uma linha de tile de planos de bits para um índice por pixel.
    #[inline]
    fn decode_row(&self, addr: u16, bpp: u8, flip: bool, out: &mut [u8]) {
        let mut planes = [0u8; 8];
        for pair in 0..usize::from(bpp / 2) {
            let word = self.vram_word(addr.wrapping_add(pair as u16 * 8));
            [planes[pair * 2], planes[pair * 2 + 1]] = word.to_le_bytes();
        }
        for (i, pixel) in out[..8].iter_mut().enumerate() {
            let bit = if flip { i } else { 7 - i };
            *pixel = planes[..usize::from(bpp)]
                .iter()
                .enumerate()
                .fold(0, |value, (plane, byte)| value | (byte >> bit & 1) << plane);
        }
    }

    // --- Mode 7 -----------------------------------------------------------

    fn render_mode7(&mut self, start: usize, end: usize, order: &Order) {
        let sign13 = |value: u16| i32::from((value << 3) as i16 >> 3);
        // O hardware só guarda 10 bits e o sinal desta diferença.
        let clip = |value: i32| if value & 0x2000 != 0 { value | !0x3ff } else { value & 0x3ff };
        let [a, b, c, d] = [0, 1, 2, 3].map(|i| i32::from(self.m7[i] as i16));
        let (center_x, center_y) = (sign13(self.m7[4]), sign13(self.m7[5]));
        let offset_x = clip(sign13(self.m7_hofs) - center_x);
        let offset_y = clip(sign13(self.m7_vofs) - center_y);
        let settings = self.regs[0x1a];
        let mosaic = self.mosaic_size(0);
        let line = i32::from(if mosaic > 1 { self.line.mosaic_y } else { self.line.number });
        let y = if settings & 2 != 0 { 255 - line } else { line };
        let origin_x =
            ((a * offset_x) & !63) + ((b * offset_y) & !63) + ((b * y) & !63) + (center_x << 8);
        let origin_y =
            ((c * offset_x) & !63) + ((d * offset_y) & !63) + ((d * y) & !63) + (center_y << 8);
        let direct = self.regs[0x30] & 1 != 0;
        let ext_bg = self.regs[0x33] & 0x40 != 0;

        for screen_x in start..end {
            let x = (screen_x - screen_x % mosaic) as i32;
            let x = if settings & 1 != 0 { 255 - x } else { x };
            let map_x = (origin_x + a * x) >> 8;
            let map_y = (origin_y + c * x) >> 8;
            let outside = (map_x | map_y) & !0x3ff != 0;
            let tile = match settings >> 6 {
                2 if outside => continue,
                3 if outside => 0,
                _ => {
                    let index = (map_y >> 3 & 127) << 7 | map_x >> 3 & 127;
                    usize::from(self.vram[index as usize * 2])
                }
            };
            let index = (tile << 6) + (map_y & 7) as usize * 8 + (map_x & 7) as usize;
            let pixel = self.vram[index * 2 + 1];
            if pixel != 0 {
                let color = if direct { direct_color(pixel, 0) } else { self.color(pixel) };
                self.plot(0, screen_x, order.bg[0][0], color, 0);
            }
            if ext_bg && pixel & 0x7f != 0 {
                let depth = order.bg[1][usize::from(pixel >> 7)];
                self.plot(1, screen_x, depth, self.color(pixel & 0x7f), 1);
            }
        }
    }

    // --- Sprites ----------------------------------------------------------

    /// Monta a linha de sprites, com os limites do hardware: 32 por linha e 34
    /// tiles.
    fn evaluate_sprites(&mut self) {
        let select = self.regs[0x01];
        let sizes: [(u16, u16); 2] = match select >> 5 {
            0 => [(8, 8), (16, 16)],
            1 => [(8, 8), (32, 32)],
            2 => [(8, 8), (64, 64)],
            3 => [(16, 16), (32, 32)],
            4 => [(16, 16), (64, 64)],
            5 => [(32, 32), (64, 64)],
            6 => [(16, 32), (32, 64)],
            _ => [(16, 32), (32, 32)],
        };
        let interlace = self.regs[0x33] & 0x02 != 0;
        let first = if self.regs[0x03] & 0x80 != 0 { usize::from(self.oam_addr >> 2) } else { 0 };
        // Um sprite com Y = 0 aparece a partir da linha 1.
        let line = self.line.number - 1;

        let mut in_range = [(0usize, 0u16); 32];
        let mut count = 0;
        for i in 0..128 {
            let sprite = (first + i) & 127;
            let (x, large) = self.sprite_x(sprite);
            let (width, height) = sizes[usize::from(large)];
            let row = line.wrapping_sub(u16::from(self.oam[sprite * 4 + 1])) & 0xff;
            let row = if interlace { row * 2 + u16::from(self.line.field) } else { row };
            if row >= height || x <= -(width as i16) && x != -256 {
                continue;
            }
            if count == 32 {
                self.obj_overflow |= 0x40;
                break;
            }
            in_range[count] = (sprite, row);
            count += 1;
        }

        // Os tiles são buscados do último sprite para o primeiro. Assim o de
        // menor índice fica por cima, e também é o primeiro a faltar no limite.
        let base = u16::from(select & 7) << 13;
        let gap = (u16::from(select >> 3 & 3) + 1) << 12;
        let mut tiles = 0;
        for &(sprite, row) in in_range[..count].iter().rev() {
            let (x, large) = self.sprite_x(sprite);
            let (width, height) = sizes[usize::from(large)];
            let character = u16::from(self.oam[sprite * 4 + 2]);
            let attributes = self.oam[sprite * 4 + 3];
            let (flip_h, flip_v) = (attributes & 0x40 != 0, attributes & 0x80 != 0);
            let row = match (flip_v, width == height) {
                (false, _) => row,
                (true, true) => height - 1 - row,
                // Nos retangulares cada metade quadrada vira por conta própria.
                (true, false) => row & width | (width - 1 - (row & (width - 1))),
            };
            let table = base.wrapping_add(if attributes & 1 != 0 { gap } else { 0 });
            let palette = 0x80 | (attributes >> 1 & 7) << 4;
            let priority = attributes >> 4 & 3;
            for column in 0..width / 8 {
                let left = x + (column * 8) as i16;
                if left <= -8 || left >= 256 {
                    continue;
                }
                if tiles == 34 {
                    self.obj_overflow |= 0x80;
                    return;
                }
                tiles += 1;
                let source = if flip_h { width / 8 - 1 - column } else { column };
                let tile = (character & 0xf0).wrapping_add(row >> 3 << 4) & 0xf0
                    | (character + source) & 0x0f;
                let mut pixels = [0; 8];
                let addr = table.wrapping_add(tile << 4).wrapping_add(row & 7);
                self.decode_row(addr, 4, flip_h, &mut pixels);
                for (i, &pixel) in pixels.iter().enumerate() {
                    let at = left + i as i16;
                    if pixel != 0 && (0..256).contains(&at) {
                        self.line.obj_color[at as usize] = palette | pixel;
                        self.line.obj_priority[at as usize] = priority;
                    }
                }
            }
        }
    }

    /// X com sinal e o bit de tamanho, da tabela alta.
    fn sprite_x(&self, sprite: usize) -> (i16, bool) {
        let extra = self.oam[0x200 + sprite / 4] >> (sprite % 4 * 2);
        let x = i16::from(self.oam[sprite * 4]) - if extra & 1 != 0 { 256 } else { 0 };
        (x, extra & 2 != 0)
    }

    // --- Mistura e saída --------------------------------------------------

    fn compose(&mut self, row: usize, start: usize, end: usize, hires: bool) {
        // SETINI bit 3: a tela secundária aparece nos meios pixels pares.
        let split = hires || self.regs[0x33] & 0x08 != 0;
        let brightness = u16::from(self.brightness());
        for x in start..end {
            let main = self.blend(x, false);
            let left = if split { self.blend(x, true) } else { main };
            let at = row + x * 2;
            self.output[at] = dim(left, brightness);
            self.output[at + 1] = dim(main, brightness);
        }
    }

    /// Cor final de uma coluna. `swap` calcula o meio pixel da tela secundária.
    #[inline(always)]
    fn blend(&self, x: usize, swap: bool) -> u16 {
        let select = self.regs[0x30];
        let math = self.regs[0x31];
        let (main, sub) = (&self.line.main, &self.line.sub);
        let (front, back) = if swap { (sub, main) } else { (main, sub) };
        // O meio pixel da esquerda sai antes de a tela principal avançar: ele se
        // mistura com a coluna anterior dela e segue a permissão daquela camada.
        let main_x = if swap { x.saturating_sub(1) } else { x };
        let inside = self.line.windows[x] & 1 << COLOR_WINDOW != 0;
        let applies = |mode: u8| match mode & 3 {
            0 => false,
            1 => !inside,
            2 => inside,
            _ => true,
        };
        let black = applies(select >> 6);
        let color = if black { 0 } else { front.color[x] };
        if math & 0x3f & 1 << main.layer[main_x] == 0 || applies(select >> 4) {
            return color;
        }
        let use_sub = select & 2 != 0;
        // Onde a tela secundária está vazia, entra a cor fixa, sem dividir.
        let empty = use_sub && !swap && back.depth[x] == 0;
        let other = if use_sub && !empty { back.color[main_x] } else { self.fixed_color };
        let half = math & 0x40 != 0 && !black && !empty;
        if math & 0x80 != 0 { subtract(color, other, half) } else { add(color, other, half) }
    }
}

/// Converte uma cor do SNES para RGB de 8 bits por componente.
pub fn to_rgb(color: u16) -> [u8; 3] {
    [0, 5, 10].map(|shift| {
        let level = (color >> shift & 31) as u8;
        level << 3 | level >> 2
    })
}

/// Aplica uma operação a cada componente de 5 bits.
#[inline(always)]
fn per_channel(a: u16, b: u16, f: impl Fn(u16, u16) -> u16) -> u16 {
    f(a & 31, b & 31) | f(a >> 5 & 31, b >> 5 & 31) << 5 | f(a >> 10 & 31, b >> 10 & 31) << 10
}

fn add(a: u16, b: u16, half: bool) -> u16 {
    per_channel(a, b, |a, b| if half { (a + b) >> 1 } else { (a + b).min(31) })
}

fn subtract(a: u16, b: u16, half: bool) -> u16 {
    per_channel(a, b, |a, b| a.saturating_sub(b) >> u16::from(half))
}

#[inline(always)]
fn dim(color: u16, brightness: u16) -> u16 {
    match brightness {
        15 => color & 0x7fff,
        0 => 0,
        _ => per_channel(color, 0, |c, _| (c * brightness + 7) / 15),
    }
}

/// Cor direta dos fundos de 8 bits: `BBGGGRRR` mais um bit da paleta em cada.
fn direct_color(pixel: u8, palette: u8) -> u16 {
    let (pixel, palette) = (u16::from(pixel), u16::from(palette));
    let red = (pixel & 7) << 2 | (palette & 1) << 1;
    let green = (pixel >> 3 & 7) << 2 | palette & 2;
    let blue = (pixel >> 6) << 3 | palette & 4;
    red | green << 5 | blue << 10
}

state!(Screen { color, depth, layer });
state!(Line { number, next_x, field, mosaic_y, main, sub, windows, obj_color, obj_priority });
