//! DSP-4, usado só no Top Gear 3000: projeta a pista, as bifurcações e os
//! sprites, e monta as tabelas de HDMA e de OAM.
//!
//! O chip é um NEC uPD7725 com programa interno próprio, que não vem na ROM do
//! jogo. Por isso aqui se reproduzem os comandos, não o processador, e as
//! respostas saem na hora.
//!
//! O protocolo e as fórmulas foram levantados por Overload e outros e aprendidos
//! no `dsp4.cpp` do Snes9x, cuja licença só permite uso não comercial. Este
//! arquivo está sujeito a ela.

use crate::state::state;
use alloc::vec::Vec;

/// Valor que encerra os comandos de tamanho variável.
const END: i16 = -0x8000;
/// Troca a distância por um desvio lateral da pista.
const TURNOFF: i16 = 0x8001_u16 as i16;
const CAR: i16 = 0x9000_u16 as i16;

/// O que os próximos dados significam.
#[derive(Clone, Copy, PartialEq)]
enum State {
    Command,
    /// Parâmetros iniciais do comando.
    Setup(u16),
    TrackDistance,
    TrackTurnoff,
    TrackStep,
    BranchStep,
    /// Cores ainda por clarear antes de devolver as linhas.
    TrackLight(u8),
    WindowDistance,
    WindowStep,
    SpriteNext,
    SpriteCar,
    SpriteCarLift,
    SpriteTerrain,
    TileHeader,
    TileData(i16),
}

impl State {
    /// Bytes que o estado espera antes de agir.
    fn length(self) -> usize {
        match self {
            Self::Command | Self::TrackDistance | Self::WindowDistance | Self::TileHeader => 2,
            Self::TrackTurnoff | Self::TrackStep => 6,
            Self::TrackLight(_) | Self::SpriteNext | Self::SpriteCarLift | Self::TileData(_) => 4,
            Self::WindowStep => 16,
            Self::SpriteCar => 14,
            Self::BranchStep | Self::SpriteTerrain => 10,
            Self::Setup(command) => match command {
                0x00 => 4,
                0x01 => 44,
                0x07 => 34,
                0x08 => 90,
                0x09 => 14,
                0x0a | 0x0b => 6,
                0x0d => 42,
                0x0f => 46,
                0x10 => 36,
                0x11 => 8,
                _ => 0,
            },
        }
    }
}

/// Projeção da pista (comandos 01, 07, 0D, 0F e 10).
#[derive(Clone, Default)]
struct Track {
    /// Pista de um desvio, dada já em coordenadas de tela (07 e 10).
    branch: bool,
    /// Tela dividida (0D).
    multiplayer: bool,
    /// Com as cores escurecendo ao longe (0F e 10).
    lighting: bool,

    distance: i16,
    bottom: i16,
    top: i16,
    center_x: i16,
    center_y: i16,
    viewport_bottom: i16,
    /// Endereço da próxima entrada da tabela de HDMA.
    pointer: i16,
    /// Primeira linha ainda não desenhada.
    raster: i16,
    lines: i16,

    // Ponto fixo 16.16.
    world_x: i32,
    world_y: i32,
    world_dx: i32,
    world_dy: i32,
    world_ddx: i16,
    world_ddy: i16,
    /// Correção de forma, só no primeiro trecho.
    envelope_x: i32,
    scroll: i16,
    envelope_scroll: i16,

    /// Ponto projetado anterior e atual: x, y e rolagem.
    from: Point,
    to: Point,
    step_x: i16,
    step_y: i16,
    turnoff_x: i16,
    turnoff_dx: i16,
}

#[derive(Clone, Copy, Default)]
struct Point {
    x: i16,
    y: i16,
    scroll_x: i16,
    scroll_y: i16,
}

/// Um dos dois polígonos cheios do comando 08, desenhados com as janelas.
#[derive(Clone, Copy, Default)]
struct Window {
    /// Limites por lado: [esquerdo, direito].
    clip_left: [i16; 2],
    clip_right: [i16; 2],
    center: [i16; 2],
    pointer: i16,
    top: i16,
    raster: i16,
    start: i16,
    plane: i16,
}

/// Projeção de sprites (comando 09).
#[derive(Clone, Default)]
struct Sprites {
    center_x: i16,
    left: i16,
    right: i16,
    top: i16,
    bottom: i16,
    /// Linhas entre o horizonte e a base da tela.
    height: i16,
    overdraw: i16,
    /// Linha a partir da qual a pista encobre o sprite.
    clip_y: i16,
    raster: i16,
    distance: i16,
    x: i16,
    y: i16,
    attr: i16,
    large: bool,
}

/// Contagem de sprites por faixa de 8 linhas e bits extras da OAM.
#[derive(Clone, Default)]
struct Oam {
    row_limit: u8,
    rows: [u8; 32],
    high: [u16; 16],
    count: usize,
}

#[derive(Clone)]
pub struct Dsp4 {
    state: State,
    input: Vec<u8>,
    read: usize,
    output: Vec<u8>,
    sent: usize,
    track: Track,
    windows: [Window; 2],
    window_distance: i16,
    sprites: Sprites,
    oam: Oam,
}

impl Default for Dsp4 {
    fn default() -> Self {
        Self {
            state: State::Command,
            input: Vec::with_capacity(90),
            read: 0,
            output: Vec::new(),
            sent: 0,
            track: Track::default(),
            windows: [Window::default(); 2],
            window_distance: 0,
            sprites: Sprites::default(),
            oam: Oam::default(),
        }
    }
}

/// Produto por uma fração 1.15, truncado.
fn scale(value: i16, factor: i16) -> i16 {
    ((i32::from(value) * i32::from(factor)) >> 15) as i16
}

/// Avanço 16.16 por linha para vencer `delta` em `lines` linhas.
fn slope(delta: i32, lines: i16) -> i32 {
    let inverse = 0x8000 / i32::from(lines.clamp(1, 63));
    delta.wrapping_mul(inverse).wrapping_mul(2)
}

/// Inteiro para 16.16, descartando o que passar de 16 bits.
fn fixed(value: i32) -> i32 {
    value << 16
}

fn integer(value: i32) -> i16 {
    (value >> 16) as i16
}

/// Posição no chip: metade de baixo é dado, a de cima é o estado.
pub fn is_mapped(addr: u32) -> bool {
    addr & 0x70_8000 == 0x30_8000
}

impl Dsp4 {
    pub fn read(&mut self, addr: u32) -> u8 {
        let value = self.peek(addr);
        if addr & 0x4000 == 0 && self.sent < self.output.len() {
            self.sent += 1;
        }
        value
    }

    pub fn peek(&self, addr: u32) -> u8 {
        if addr & 0x4000 != 0 {
            return 0x80; // Sempre pronto
        }
        self.output.get(self.sent).copied().unwrap_or(0xff)
    }

    pub fn write(&mut self, addr: u32, value: u8) {
        if addr & 0x4000 != 0 {
            return;
        }
        // O registrador é um só: escrever com resposta pendente a consome.
        if self.sent < self.output.len() {
            self.sent += 1;
            return;
        }
        self.input.push(value);
        while self.input.len() == self.state.length() {
            self.read = 0;
            self.state = self.step();
            self.input.clear();
            if self.state.length() != 0 {
                break;
            }
        }
    }

    // --- Entrada e saída --------------------------------------------------

    fn word(&mut self) -> i16 {
        let bytes = [self.input[self.read], self.input[self.read + 1]];
        self.read += 2;
        i16::from_le_bytes(bytes)
    }

    fn words<const N: usize>(&mut self) -> [i16; N] {
        core::array::from_fn(|_| self.word())
    }

    fn long(&mut self) -> i32 {
        let low = self.word() as u16;
        i32::from(self.word()) << 16 | i32::from(low)
    }

    fn clear(&mut self) {
        self.output.clear();
        self.sent = 0;
    }

    fn put(&mut self, value: i16) {
        self.output.extend(value.to_le_bytes());
    }

    // --- Comandos ---------------------------------------------------------

    fn step(&mut self) -> State {
        match self.state {
            State::Command => {
                self.clear();
                match self.word() as u16 {
                    command @ (0x00..=0x01 | 0x03 | 0x05..=0x0b | 0x0d..=0x11) => {
                        State::Setup(command)
                    }
                    _ => State::Command,
                }
            }
            State::Setup(command) => self.setup(command),
            State::TrackDistance => self.track_distance(),
            State::TrackTurnoff => {
                let [distance, turnoff_x, turnoff_dx] = self.words();
                let track = &mut self.track;
                let shift = scale(turnoff_x, distance);
                track.from.x = track.from.x.wrapping_add(shift);
                track.from.scroll_x = track.from.scroll_x.wrapping_add(shift);
                track.turnoff_x = turnoff_x.wrapping_add(turnoff_dx);
                track.turnoff_dx = turnoff_dx;
                State::TrackDistance
            }
            State::TrackStep => {
                let [ddy, ddx, scroll] = self.words();
                self.track.world_ddy = ddy;
                self.track.world_ddx = ddx;
                self.track.envelope_scroll = scroll;
                self.track.envelope_x = 0;
                self.project_track()
            }
            State::BranchStep => {
                self.read_branch_point();
                // O comando 10 ignora o quinto valor.
                let scroll = self.word();
                if !self.track.lighting {
                    self.track.envelope_scroll = scroll;
                }
                self.project_track()
            }
            State::TrackLight(left) => {
                let [brightness, color] = self.words();
                let channel = |shift: u32| {
                    let level = i32::from(color >> shift & 0x1f);
                    ((((level * i32::from(brightness)) >> 15) & 0x1f) << shift) as i16
                };
                self.clear();
                self.put(channel(0) | channel(5) | channel(10));
                if left > 1 {
                    return State::TrackLight(left - 1);
                }
                self.draw_track();
                self.finish_track()
            }
            State::WindowDistance => {
                self.window_distance = self.word();
                if self.window_distance != END {
                    return State::WindowStep;
                }
                self.clear();
                self.put(0);
                State::Command
            }
            State::WindowStep => self.project_windows(),
            State::SpriteNext => self.next_sprite(),
            State::SpriteCar => self.project_car(),
            State::SpriteCarLift => {
                let [lift, attr] = self.words();
                self.sprites.y = self.sprites.y.wrapping_add(lift);
                self.start_tiles(attr)
            }
            State::SpriteTerrain => {
                let [scroll, _, x, y, attr] = self.words();
                let sprites = &mut self.sprites;
                sprites.x =
                    sprites.center_x.wrapping_add(scale(x, sprites.distance)).wrapping_sub(scroll);
                sprites.y = sprites
                    .bottom
                    .wrapping_sub(sprites.height.wrapping_sub(sprites.raster))
                    .wrapping_add(scale(y, sprites.distance));
                self.start_tiles(attr)
            }
            State::TileHeader => self.tile_header(),
            State::TileData(attr) => self.tile(attr),
        }
    }

    fn setup(&mut self, command: u16) -> State {
        match command {
            0x00 => {
                let [a, b] = self.words();
                self.clear();
                self.output.extend((i32::from(a) * i32::from(b)).to_le_bytes());
            }
            0x01 | 0x07 | 0x0d | 0x0f | 0x10 => return self.setup_track(command),
            // Limite de sprites por faixa: um jogador ou tela dividida.
            0x03 | 0x0e => {
                self.oam.row_limit = if command == 0x03 { 33 } else { 16 };
                self.oam.rows = [0; 32];
            }
            0x05 => {
                self.oam.high = [0; 16];
                self.oam.count = 0;
            }
            0x06 => {
                self.clear();
                for word in self.oam.high {
                    self.put(word as i16);
                }
            }
            0x08 => return self.setup_windows(),
            0x09 => {
                let [center_x, center_y, _, left, right, top, bottom] = self.words();
                self.sprites = Sprites {
                    center_x,
                    left,
                    right,
                    top,
                    bottom,
                    height: bottom.wrapping_sub(center_y),
                    overdraw: 0x100,
                    clip_y: self.sprites.clip_y,
                    ..Sprites::default()
                };
                return State::SpriteNext;
            }
            0x0a => {
                // Cada dígito, com sinal, vira um deslocamento de 48 em 48.
                let [_, value, _] = self.words();
                self.clear();
                for shift in [8, 12, 0, 4] {
                    let digit = (value << (12 - shift)) >> 12;
                    self.put(digit * 0x30);
                }
            }
            0x0b => {
                let [x, y, attr] = self.words();
                self.clear();
                if !self.put_sprite(x, y, attr, false) {
                    self.put(0);
                }
            }
            0x11 => {
                // Quatro posições na escala de 341 pontos da linha.
                let [d, c, b, a] = self.words();
                let digit = |value: i16, shift: u32, mask: i32| {
                    ((i32::from(value) * 0x155) >> shift & mask) as u16
                };
                self.clear();
                let packed = digit(a, 2, 0xf000)
                    | digit(b, 6, 0x0f00)
                    | digit(c, 10, 0x00f0)
                    | digit(d, 14, 0x000f);
                self.put(packed as i16);
            }
            _ => {}
        }
        State::Command
    }

    // --- Pista ------------------------------------------------------------

    fn setup_track(&mut self, command: u16) -> State {
        // O desvio em curso continua valendo no comando 0D.
        let (turnoff_x, turnoff_dx) = match command {
            0x01 | 0x0f => (0, 0),
            _ => (self.track.turnoff_x, self.track.turnoff_dx),
        };
        self.track = Track {
            branch: matches!(command, 0x07 | 0x10),
            multiplayer: command == 0x0d,
            lighting: matches!(command, 0x0f | 0x10),
            turnoff_x,
            turnoff_dx,
            ..Track::default()
        };
        if self.track.lighting {
            self.word();
        }
        self.track.world_y = self.long();
        self.track.bottom = self.word();
        self.track.top = self.word();
        self.track.center_y = self.word();
        self.track.viewport_bottom = self.word();
        self.track.world_x = self.long();
        self.track.center_x = self.word();
        self.track.pointer = self.word();
        self.track.scroll = self.word();
        if self.track.branch {
            self.track.distance = self.word();
            self.read_branch_point();
        } else {
            self.track.world_dy = self.long();
            self.track.world_dx = self.long();
            self.track.distance = self.word();
            self.word();
            self.track.envelope_x =
                if command == 0x0d { i32::from(self.word()) << 8 } else { self.long() };
            self.track.world_ddy = self.word();
            self.track.world_ddx = self.word();
        }
        self.track.envelope_scroll = self.word();

        let track = &mut self.track;
        track.raster = track.bottom;
        track.from = Point {
            x: integer(track.world_x.wrapping_add(track.envelope_x)),
            y: integer(track.world_y),
            scroll_x: integer(track.world_x),
            scroll_y: track.scroll,
        };
        self.project_track()
    }

    /// Ponto de uma bifurcação e quanto ele se desloca com a distância.
    fn read_branch_point(&mut self) {
        let [y, dy, x, dx] = self.words();
        let track = &mut self.track;
        track.to.x = x;
        track.to.y = y;
        track.step_x = scale(dx, track.distance);
        track.step_y = scale(dy, track.distance);
    }

    fn track_distance(&mut self) -> State {
        self.track.distance = self.word();
        match self.track.distance {
            END => State::Command,
            _ if self.track.branch => State::BranchStep,
            TURNOFF if !self.track.multiplayer => State::TrackTurnoff,
            _ => State::TrackStep,
        }
    }

    /// Projeta o próximo trecho e informa quantas linhas ele ocupa.
    fn project_track(&mut self) -> State {
        self.clear();
        let track = &mut self.track;
        if track.branch {
            track.to.x = track.to.x.wrapping_add(track.step_x);
            track.to.y = track.to.y.wrapping_add(track.step_y);
        } else {
            let x = integer(track.world_x.wrapping_add(track.envelope_x));
            let y = integer(track.world_y);
            track.to.x = scale(x, track.distance);
            if !track.lighting {
                track.to.x = track.to.x.wrapping_add(scale(track.turnoff_x, track.distance));
            }
            track.to.y = scale(y, track.distance);
        }
        track.to.scroll_x = track.to.x;
        track.to.scroll_y =
            scale(track.scroll, track.distance).wrapping_add(track.bottom).wrapping_sub(track.to.y);

        let (from_y, to_y) = (track.from.y, track.to.y);
        let start = if track.branch || track.multiplayer { from_y } else { track.raster };
        track.lines = start.wrapping_sub(to_y);
        // Não redesenha o que um trecho mais próximo já cobriu.
        if to_y >= track.raster {
            track.lines = 0;
        } else {
            track.raster = to_y;
        }
        // Passou do topo da janela: só completa o que falta.
        if to_y < track.top {
            track.lines = if from_y >= track.top { from_y.wrapping_sub(track.top) } else { 0 };
        }

        let track = self.track.clone();
        if track.branch {
            self.put(track.to.x);
            self.put(track.to.y);
        } else {
            self.put(integer(track.world_x.wrapping_add(track.envelope_x)));
            self.put(track.to.x);
            self.put(integer(track.world_y));
            self.put(track.to.y);
        }
        self.put(track.lines);
        if track.lines != 0 {
            if track.lighting {
                return State::TrackLight(4);
            }
            self.draw_track();
        }
        self.finish_track()
    }

    /// Uma entrada por linha: ponteiro de HDMA, rolagem vertical e horizontal.
    fn draw_track(&mut self) {
        let Point { scroll_x, scroll_y, .. } = self.track.from;
        let track = &self.track;
        let lines = track.lines;
        let delta = |to: i16, from: i16| slope(i32::from(to) - i32::from(from), lines);
        let dx = delta(track.to.scroll_x, scroll_x);
        let dy = delta(track.to.scroll_y, scroll_y);
        let mut x = fixed(i32::from(track.center_x) + i32::from(scroll_x));
        let mut y = fixed(
            i32::from(scroll_y) + i32::from(track.envelope_scroll) + i32::from(track.center_y)
                - i32::from(track.viewport_bottom)
                - i32::from(track.scroll),
        );
        for _ in 0..lines {
            self.put(self.track.pointer);
            self.put(integer(y.wrapping_add(0x8000)));
            self.put(integer(x.wrapping_add(0x8000)));
            self.track.pointer = self.track.pointer.wrapping_sub(4);
            x = x.wrapping_add(dx);
            y = y.wrapping_add(dy);
        }
    }

    fn finish_track(&mut self) -> State {
        let track = &mut self.track;
        track.from = track.to;
        if !track.branch {
            track.world_dx = track.world_dx.wrapping_add(i32::from(track.world_ddx) << 8);
            track.world_dy = track.world_dy.wrapping_add(i32::from(track.world_ddy) << 8);
            track.world_x =
                track.world_x.wrapping_add(track.world_dx).wrapping_add(track.envelope_x);
            track.world_y = track.world_y.wrapping_add(track.world_dy);
            if !track.multiplayer {
                track.turnoff_x = track.turnoff_x.wrapping_add(track.turnoff_dx);
            }
        }
        State::TrackDistance
    }

    // --- Polígonos cheios -------------------------------------------------

    fn setup_windows(&mut self) -> State {
        // Todos os pares vêm na ordem polígono 1, polígono 2.
        let clip_right: [i16; 4] = self.words();
        let clip_left: [i16; 4] = self.words();
        self.read += 16; // Constantes sem uso conhecido
        let center: [i16; 4] = self.words();
        let pointer: [i16; 4] = self.words();
        let _bottom: [i16; 4] = self.words();
        let top: [i16; 4] = self.words();
        self.read += 8;
        let distance = self.word();
        let view: [i16; 4] = self.words();
        let envelope: [i16; 4] = self.words();
        self.windows = core::array::from_fn(|i| Window {
            clip_left: [clip_left[i * 2], clip_left[i * 2 + 1]],
            clip_right: [clip_right[i * 2], clip_right[i * 2 + 1]],
            center: [center[i * 2], center[i * 2 + 1]],
            pointer: pointer[i * 2],
            top: top[i * 2],
            raster: view[i * 2 + 1],
            start: view[i * 2],
            plane: distance,
        });
        self.clear();
        let window = self.windows[0];
        for (side, envelope) in envelope.into_iter().take(2).enumerate() {
            let x = window.center[side].wrapping_sub(window.start).wrapping_add(envelope);
            self.output.push(window.clip(side, x));
        }
        State::WindowDistance
    }

    fn project_windows(&mut self) -> State {
        let view: [i16; 4] = self.words();
        let envelopes: [i16; 4] = self.words();
        let distance = self.window_distance;
        self.clear();
        for i in 0..2 {
            let y = view[i * 2 + 1];
            let envelope = [envelopes[i * 2], envelopes[i * 2 + 1]];
            let window = &mut self.windows[i];
            let mut lines = window.raster.wrapping_sub(y).max(0);
            if lines > 0 {
                window.raster = y;
            }
            if y < window.top {
                lines = 0;
            }
            // Estes valores mandam o polígono 1 seguir o 2 na bifurcação.
            let follow = envelope[0] == 0xc001_u16 as i16 || envelope[1] == 0x3fff;
            let guide = if lines != 0 && follow { 1 } else { i };
            let (start, plane) = (self.windows[guide].start, self.windows[guide].plane);
            let view_x = view[guide * 2];

            self.put(lines);
            if lines != 0 {
                let mut edge = [0; 2];
                let mut step = [0; 2];
                for side in 0..2 {
                    let near = scale(envelope[side], plane);
                    let far = scale(envelope[side], distance);
                    let from = view_x.wrapping_add(near);
                    let to = start.wrapping_add(far);
                    step[side] = slope(i32::from(to) - i32::from(from), lines);
                    edge[side] = fixed(
                        i32::from(self.windows[i].center[side]) - i32::from(start)
                            + i32::from(near),
                    );
                }
                self.windows[i].plane = distance;
                for _ in 0..lines {
                    self.put(self.windows[i].pointer);
                    for side in 0..2 {
                        edge[side] = edge[side].wrapping_add(step[side]);
                        let x = self.windows[i].clip(side, integer(edge[side]));
                        self.output.push(x);
                    }
                    self.windows[i].pointer = self.windows[i].pointer.wrapping_sub(4);
                }
            }
            self.windows[i].start = view_x;
        }
        State::WindowDistance
    }

    // --- Sprites ----------------------------------------------------------

    fn next_sprite(&mut self) -> State {
        let [raster, distance] = self.words();
        let sprites = &mut self.sprites;
        sprites.raster = raster;
        sprites.distance = distance;
        if raster < sprites.overdraw {
            sprites.overdraw = raster;
            sprites.clip_y = sprites.bottom.wrapping_sub(sprites.height.wrapping_sub(raster));
        }
        match distance {
            END => State::Command,
            0 => State::SpriteNext,
            CAR => State::SpriteCar,
            _ => State::SpriteTerrain,
        }
    }

    fn project_car(&mut self) -> State {
        let [energy, impact_back, back, impact_left, left, distance, right] = self.words();
        // Uma batida empurra o carro na direção do impacto.
        let push = |from: i16, to: i16| {
            let delta = i32::from(from) - i32::from(to);
            (i32::from(energy as u16).wrapping_mul(delta) >> 16) as i16
        };
        let x = right.wrapping_sub(left).wrapping_sub(push(impact_left, left));
        let y = back.wrapping_sub(push(back, impact_back));
        let sprites = &mut self.sprites;
        sprites.distance = distance;
        sprites.x = sprites.center_x.wrapping_add(scale(x, distance));
        sprites.y = sprites.bottom.wrapping_sub(sprites.height.wrapping_sub(scale(y, distance)));
        self.clear();
        self.put(x);
        State::SpriteCarLift
    }

    fn start_tiles(&mut self, attr: i16) -> State {
        self.sprites.attr = attr;
        self.sprites.large = true;
        State::TileHeader
    }

    /// Zero passa dos tiles de 16x16 para os de 8x8 e, depois, encerra o sprite.
    fn tile_header(&mut self) -> State {
        let header = self.word();
        match header as u16 >> 8 {
            _ if header == END => State::Command,
            _ if header == 0 && self.sprites.large => {
                self.sprites.large = false;
                State::TileHeader
            }
            0x20 | 0x2e | 0x40 | 0x60 | 0xa0 | 0xc0 | 0xe0 => State::TileData(header),
            _ => State::SpriteNext,
        }
    }

    fn tile(&mut self, attr: i16) -> State {
        let [dy, dx] = self.words();
        let Sprites { left, right, top, bottom, clip_y, large, .. } = self.sprites;
        let x = self.sprites.x.wrapping_add(dx);
        let y = self.sprites.y.wrapping_add(dy);
        let attr = self.sprites.attr.wrapping_add(attr);
        // Um tile pode aparecer só em parte.
        let margin = if large { 15 } else { 7 };
        let within = |value: i16, low: i16, high: i16| {
            i32::from(value) >= i32::from(low) - margin && value <= high
        };
        self.clear();
        let mut fits = true;
        if within(x, left, right) {
            // Um tile transparente por cima recorta o que a pista encobre.
            if within(y, clip_y, clip_y) && within(clip_y, top, bottom) {
                fits = self.put_sprite(x, clip_y, 0x00ee, large);
            }
            if fits && within(y, top, bottom) && y <= clip_y {
                self.put_sprite(x, y, attr, large);
            }
        }
        self.put(0);
        State::TileHeader
    }

    /// Devolve um sprite pronto para a OAM, se ainda couber nas suas linhas.
    fn put_sprite(&mut self, x: i16, y: i16, attr: i16, large: bool) -> bool {
        let row = usize::from(y as u16 >> 3 & 0x1f);
        let rows = [row, (row + 1) & 0x1f];
        let (rows, width) = if large { (&rows[..], 2) } else { (&rows[..1], 1) };
        let oam = &mut self.oam;
        let visible = y < 0 || y & 0x1ff < 0xeb;
        let full = rows.iter().any(|&row| oam.rows[row] + width > oam.row_limit);
        if !visible || full || oam.count >= 128 {
            return false;
        }
        for &row in rows {
            oam.rows[row] += width;
        }
        // Dois bits por sprite: x fora da tela e tamanho.
        let bits = u16::from(!(0..=255).contains(&x)) | u16::from(large) << 1;
        oam.high[oam.count / 8] |= bits << (oam.count % 8 * 2);
        oam.count += 1;
        self.put(1);
        self.output.extend([x as u8, y as u8]);
        self.put(attr);
        true
    }
}

impl Window {
    fn clip(&self, side: usize, x: i16) -> u8 {
        x.max(self.clip_left[side]).min(self.clip_right[side]) as u8
    }
}

state!(Track {
    branch,
    multiplayer,
    lighting,
    distance,
    bottom,
    top,
    center_x,
    center_y,
    viewport_bottom,
    pointer,
    raster,
    lines,
    world_x,
    world_y,
    world_dx,
    world_dy,
    world_ddx,
    world_ddy,
    envelope_x,
    scroll,
    envelope_scroll,
    from,
    to,
    step_x,
    step_y,
    turnoff_x,
    turnoff_dx
});
state!(Point { x, y, scroll_x, scroll_y });
state!(Window { clip_left, clip_right, center, pointer, top, raster, start, plane });
state!(Sprites {
    center_x,
    left,
    right,
    top,
    bottom,
    height,
    overdraw,
    clip_y,
    raster,
    distance,
    x,
    y,
    attr,
    large
});
state!(Oam { row_limit, rows, high, count });
state!(Dsp4 { state, input, read, output, sent, track, windows, window_distance, sprites, oam });

impl crate::state::State for State {
    fn save(&self, out: &mut Vec<u8>) {
        let (kind, value) = match *self {
            Self::Command => (0, 0),
            Self::Setup(command) => (1, command),
            Self::TrackDistance => (2, 0),
            Self::TrackTurnoff => (3, 0),
            Self::TrackStep => (4, 0),
            Self::BranchStep => (5, 0),
            Self::TrackLight(left) => (6, left.into()),
            Self::WindowDistance => (7, 0),
            Self::WindowStep => (8, 0),
            Self::SpriteNext => (9, 0),
            Self::SpriteCar => (10, 0),
            Self::SpriteCarLift => (11, 0),
            Self::SpriteTerrain => (12, 0),
            Self::TileHeader => (13, 0),
            Self::TileData(attr) => (14, attr as u16),
        };
        (kind as u8, value).save(out);
    }

    fn load(&mut self, input: &mut &[u8]) -> Option<()> {
        let mut data = (0_u8, 0_u16);
        data.load(input)?;
        *self = match data {
            (0, _) => Self::Command,
            (1, command) => Self::Setup(command),
            (2, _) => Self::TrackDistance,
            (3, _) => Self::TrackTurnoff,
            (4, _) => Self::TrackStep,
            (5, _) => Self::BranchStep,
            (6, left) => Self::TrackLight(left as u8),
            (7, _) => Self::WindowDistance,
            (8, _) => Self::WindowStep,
            (9, _) => Self::SpriteNext,
            (10, _) => Self::SpriteCar,
            (11, _) => Self::SpriteCarLift,
            (12, _) => Self::SpriteTerrain,
            (13, _) => Self::TileHeader,
            (14, attr) => Self::TileData(attr as i16),
            _ => return None,
        };
        Some(())
    }
}
