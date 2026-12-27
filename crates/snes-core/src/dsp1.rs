//! DSP-1, de Super Mario Kart, Pilotwings e mais uma dúzia de jogos: faz as
//! contas do modo 7 em perspectiva e das rotações em três dimensões.
//!
//! O chip é um NEC uPD7725 com programa interno próprio, que não vem na ROM do
//! jogo. Por isso aqui se reproduzem os comandos, não o processador, e as
//! respostas saem na hora. A revisão é a DSP-1B.
//!
//! O funcionamento foi levantado por Overload, The Dumper, Neviksti e Andreas
//! Naive. A implementação é própria, conferida resposta por resposta com a do
//! bsnes, inclusive nos arredondamentos, de que os jogos dependem.
//!
//! Os números são frações com sinal de 16 bits (0x7fff é quase 1) e, quando a
//! faixa é grande, um coeficiente com expoente. Uma volta inteira é 65536.

use crate::cartridge::Mapping;
use crate::state::{state, state_enum};

/// Bits altos do registrador de estado: pronto, segunda metade da palavra e à
/// espera de um comando de 8 bits.
const READY: u8 = 0x80;
const HIGH_BYTE: u8 = 0x10;
const COMMAND: u8 = 0x04;

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Command,
    Input,
    Output,
}

#[derive(Clone)]
pub struct Dsp1 {
    phase: Phase,
    command: u8,
    status: u8,
    /// Registrador de dados: o mesmo para a ida e a volta.
    data: u16,
    /// Palavras já trocadas na fase atual.
    count: u16,
    input: [i16; 7],
    output: [i16; 4],
    /// Uma matriz para cada objeto: A, B e C.
    matrices: [[[i16; 3]; 3]; 3],
    camera: Camera,
}

/// Ponto de vista definido pelo comando 02 e usado pelos de projeção.
#[derive(Clone, Default)]
struct Camera {
    /// Distância até a tela, inteira e normalizada.
    screen: i16,
    screen_scale: Float,
    /// Vetores da tela: para fora, para a direita e para cima.
    normal: [i16; 3],
    right: [i16; 3],
    up: [i16; 3],
    /// Centro da tela no mundo.
    middle: [i16; 3],
    /// Projeção do centro da tela no chão.
    ground: [i16; 2],
    height: Float,
    sin_azimuth: i16,
    cos_azimuth: i16,
    sin_zenith: i16,
    /// Distância vertical entre o centro da tela e o ponto de vista.
    offset: i16,
    /// Secante do zênite limitado, antes e depois da correção do horizonte.
    secant: Float,
    raster_secant: Float,
}

/// `c * 2^e`, com `c` entre 1/2 e 1 em valor absoluto quando normalizado.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Float {
    c: i16,
    e: i16,
}

// --- Aritmética -----------------------------------------------------------

/// Seno de um quarto de volta, em 64 passos.
const QUARTER: [i16; 65] = [
    0, 804, 1607, 2410, 3211, 4011, 4808, 5602, 6392, 7179, 7961, 8739, 9512, 10278, 11039, 11793,
    12539, 13278, 14010, 14732, 15446, 16151, 16846, 17530, 18204, 18868, 19519, 20159, 20787,
    21403, 22005, 22594, 23170, 23732, 24279, 24812, 25330, 25832, 26319, 26790, 27245, 27684,
    28106, 28511, 28898, 29269, 29621, 29956, 30273, 30572, 30852, 31114, 31357, 31581, 31785,
    31971, 32138, 32285, 32413, 32521, 32610, 32679, 32728, 32758, 32767,
];

/// Maior zênite aceito, conforme a ordem de grandeza da altura.
const MAX_ZENITH: [i16; 16] = [
    0x38b4, 0x38b7, 0x38ba, 0x38be, 0x38c0, 0x38c4, 0x38c7, 0x38ca, 0x38ce, 0x38d0, 0x38d4, 0x38d7,
    0x38da, 0x38dd, 0x38e0, 0x38e4,
];

/// Produto de duas frações, arredondado para baixo.
fn mul(a: i32, b: i32) -> i32 {
    a.wrapping_mul(b) >> 15
}

fn mul16(a: i16, b: i16) -> i16 {
    mul(a.into(), b.into()) as i16
}

/// Seno no ponto `index` de 256 por volta.
fn node(index: usize) -> i32 {
    let value = match index % 128 {
        i @ 0..=64 => QUARTER[i],
        i => QUARTER[128 - i],
    };
    if index % 256 < 128 { value.into() } else { -i32::from(value) }
}

/// O que falta do ângulo entre dois pontos da tabela, em radianos.
fn rest(angle: i16) -> i32 {
    i32::from(angle & 0xff) * 355 / 113
}

fn sin(angle: i16) -> i16 {
    if angle < 0 {
        return if angle == i16::MIN { 0 } else { -sin(-angle) };
    }
    let index = (angle >> 8) as usize;
    (node(index) + mul(rest(angle), node(index + 64))).min(0x7fff) as i16
}

fn cos(angle: i16) -> i16 {
    if angle == i16::MIN {
        return i16::MIN;
    }
    let angle = angle.abs();
    let index = (angle >> 8) as usize;
    let value = node(index + 64) - mul(rest(angle), node(index));
    if value < -0x8000 { -0x7fff } else { value as i16 }
}

/// Bits repetidos do sinal, em um número de `bits` bits.
fn redundant_signs(value: i32, bits: u32) -> i16 {
    let magnitude = if value < 0 { !value } else { value };
    (magnitude.leading_zeros() - (32 - bits) - 1) as i16
}

impl Float {
    /// `value * 2^e`, com o coeficiente ocupando todos os bits.
    fn new(value: i16, e: i16) -> Self {
        let shift = redundant_signs(value.into(), 16);
        Self { c: value << shift, e: e.wrapping_sub(shift) }
    }

    /// De um produto de 31 bits. O expoente sai com o sinal trocado: é a
    /// quantidade de bits deslocados.
    fn from_product(value: i32) -> Self {
        let value = value << 1 >> 1;
        let shift = redundant_signs(value, 31);
        Self { c: ((i64::from(value) << shift) >> 15) as i16, e: shift }
    }

    /// Volta a uma fração comum. O que passar de 1 fica no limite.
    fn clip(self) -> i16 {
        match (self.e, self.c) {
            (1.., c) => c.signum() * 0x7fff,
            (-15..=0, c) => c >> -self.e,
            _ => 0,
        }
    }

    /// Inverso por duas voltas do método de Newton, a partir de uma tabela.
    fn inverse(self) -> Self {
        if self.c == 0 {
            return Self { c: 0x7fff, e: 0x2f };
        }
        let c = self.c.max(-0x7fff).abs();
        let shift = c.leading_zeros() as i16 - 1;
        let c = i32::from(c << shift);
        let mut e = self.e.wrapping_sub(shift);
        let inverse = match (c, self.c > 0) {
            (0x4000, true) => 0x7fff,
            (0x4000, false) => {
                e = e.wrapping_sub(1);
                -0x4000
            }
            (_, positive) => {
                // 1 / 2c no começo de cada um dos 128 trechos.
                let start = c & !0x7f;
                let mut guess = (((1 << 30) / start + 1) >> 1).min(0x7fff);
                for _ in 0..2 {
                    guess = i32::from(((guess + mul(-guess, mul(c, guess))) << 1) as i16);
                }
                (if positive { guess } else { -guess }) as i16
            }
        };
        Self { c: inverse, e: 1_i16.wrapping_sub(e) }
    }
}

/// Raiz de `index / 64`. A pequena sobra repete o arredondamento da tabela do
/// chip no ponto 63.
fn root_node(index: i32) -> i32 {
    (0x7fff * 0x7fff * u64::from(index.max(0).unsigned_abs()) / 64 + 8).isqrt() as i32
}

/// Raiz quadrada de `value`, por interpolação entre 48 pontos.
fn square_root(value: i32) -> i16 {
    if value == 0 {
        return 0;
    }
    let Float { mut c, e } = Float::from_product(value);
    if e & 1 != 0 {
        c = mul16(c, 0x4000);
    }
    let index = i32::from(c) >> 9;
    let (from, to) = (root_node(index), root_node(index + 1));
    let root = (((to - from) * i32::from(c & 0x1ff)) >> 9) + from;
    (root as i16) >> (e >> 1)
}

/// Desloca para igualar expoentes. Sem deslocamento, o chip multiplica por
/// quase 1.
fn align(value: i16, shift: i16) -> i16 {
    match shift {
        0 => mul16(value, 0x7fff),
        1..=15 => value >> shift,
        _ => 0,
    }
}

/// Soma dos produtos, cada um arredondado antes.
fn dot(a: [i16; 3], b: [i16; 3]) -> i16 {
    a.iter().zip(b).fold(0_i16, |sum, (&a, b)| sum.wrapping_add(mul16(a, b)))
}

/// Soma dos produtos, sem arredondar.
fn sum_of_products(pairs: &[(i16, i16)]) -> i32 {
    pairs.iter().fold(0, |sum, &(a, b)| sum.wrapping_add(i32::from(a) * i32::from(b)))
}

/// Gira um ponto no plano.
fn rotate(angle: i16, x: i16, y: i16) -> [i16; 2] {
    let (sin, cos) = (sin(angle), cos(angle));
    [mul16(y, sin).wrapping_add(mul16(x, cos)), mul16(y, cos).wrapping_sub(mul16(x, sin))]
}

/// Matriz de um corpo girado em torno de z, y e x, com a escala pela metade.
fn attitude([scale, z, y, x]: [i16; 4]) -> [[i16; 3]; 3] {
    let wide = |value: i16| i32::from(value);
    let scale = wide(scale >> 1);
    let (sin_z, cos_z) = (wide(sin(z)), wide(cos(z)));
    let (sin_y, cos_y) = (wide(sin(y)), wide(cos(y)));
    let (sin_x, cos_x) = (wide(sin(x)), wide(cos(x)));
    let (s, c) = (mul(scale, sin_z), mul(scale, cos_z));
    [
        [
            mul(c, cos_y),
            mul(s, cos_x) + mul(mul(c, sin_x), sin_y),
            mul(s, sin_x) - mul(mul(c, cos_x), sin_y),
        ],
        [
            -mul(s, cos_y),
            mul(c, cos_x) - mul(mul(s, sin_x), sin_y),
            mul(c, sin_x) + mul(mul(s, cos_x), sin_y),
        ],
        [mul(scale, sin_y), -mul(mul(scale, sin_x), cos_y), mul(mul(scale, cos_x), cos_y)],
    ]
    .map(|row| row.map(|value| value as i16))
}

/// Novos ângulos de um corpo depois de pequenos giros nos eixos dele.
fn gyrate(input: &[i16; 7]) -> [i16; 3] {
    let [z, x, y, up, front, left, _] = *input;
    let (sin_y, cos_y) = (sin(y), cos(y));
    let secant = Float { c: cos(x), e: 0 }.inverse();

    let turn =
        Float::from_product(sum_of_products(&[(up, cos_y)]) - sum_of_products(&[(front, sin_y)]));
    let turn = Float::new(mul16(turn.c, secant.c), secant.e.wrapping_sub(turn.e));
    let new_z = z.wrapping_add(turn.clip());

    let new_x = x.wrapping_add(mul16(up, sin_y)).wrapping_add(mul16(front, cos_y));

    let turn = Float::from_product(sum_of_products(&[(up, cos_y), (front, sin_y)]));
    let sine = Float::new(sin(x), secant.e.wrapping_sub(turn.e));
    let tangent = mul(secant.c.into(), sine.c.into());
    let turn = Float::new((-mul(turn.c.into(), tangent)) as i16, sine.e);
    let new_y = y.wrapping_add(turn.clip()).wrapping_add(left);
    [new_z, new_x, new_y]
}

impl Camera {
    /// Comando 02. Devolve a linha do centro, a do horizonte e o ponto do chão
    /// no centro da tela.
    fn set(&mut self, input: &[i16; 7]) -> [i16; 4] {
        let [x, y, z, distance, screen, azimuth, zenith] = *input;
        self.screen = screen;
        self.screen_scale = Float::new(screen, 0);
        let (sin_a, cos_a) = (sin(azimuth), cos(azimuth));
        let (sin_z, cos_z) = (sin(zenith), cos(zenith));
        (self.sin_azimuth, self.cos_azimuth, self.sin_zenith) = (sin_a, cos_a, sin_z);
        let minus = |value: i16| -i32::from(value);
        let one = 0x7fff;
        self.normal =
            [mul(sin_z.into(), minus(sin_a)) as i16, mul16(sin_z, cos_a), mul16(cos_z, one)];
        self.right = [mul16(cos_a, one), mul16(sin_a, one), 0];
        self.up = [
            mul(cos_z.into(), minus(sin_a)) as i16,
            mul16(cos_z, cos_a),
            mul(minus(sin_z), one.into()) as i16,
        ];

        // Do ponto de base até o olho, e do olho até a tela.
        let base = [x, y, z];
        let eye = [0, 1, 2].map(|i| base[i].wrapping_add(mul16(distance, self.normal[i])));
        self.middle = [0, 1, 2].map(|i| eye[i].wrapping_sub(mul16(screen, self.normal[i])));
        self.height = Float::new(eye[2], 0);

        // O zênite tem um limite, para o chão não sumir da tela.
        let limit = MAX_ZENITH[usize::from(self.height.e.unsigned_abs())];
        let (limit, clipped) =
            if zenith < 0 { (-limit, zenith.max(1 - limit)) } else { (limit, zenith.min(limit)) };
        let (sin_c, mut cos_c) = (sin(clipped), cos(clipped));

        // Distância no chão entre o olho e o centro da tela.
        self.secant = Float { c: cos_c, e: 0 }.inverse();
        let reach = Float::new(mul16(self.height.c, self.secant.c), self.height.e);
        let reach = Float { e: reach.e.wrapping_add(self.secant.e), ..reach }.clip();
        let reach = mul16(reach, sin_c);
        self.ground =
            [eye[0].wrapping_add(mul16(reach, sin_a)), eye[1].wrapping_sub(mul16(reach, cos_a))];

        // Fora do limite, duas séries curtas corrigem o centro e o horizonte.
        let mut center = 0_i16;
        if zenith != clipped || zenith == limit {
            let excess = zenith.max(-0x7fff).wrapping_sub(limit);
            let excess = if excess >= 0 { excess - 1 } else { excess };
            let angle = !(excess << 2);
            let tangent = mul16(mul16(angle, 0x14ac), angle).wrapping_add(0x6488);
            let tangent = mul(tangent.into(), angle.into());
            center = center.wrapping_sub(mul(tangent, screen.into()) as i16);
            let square = mul16(angle, angle);
            let secant = mul16(square, 0x0a26).wrapping_add(0x277a);
            let secant = mul(square.into(), secant.into());
            cos_c = cos_c.wrapping_add(mul(secant, cos_c.into()) as i16);
        }

        self.offset = mul16(screen, cos_c);
        let cosecant = Float { c: sin_c, e: 0 }.inverse();
        let horizon = Float::new(self.offset, cosecant.e);
        let mut horizon = Float::new(mul16(horizon.c, cosecant.c), horizon.e);
        if horizon.c == i16::MIN {
            horizon = Float { c: horizon.c >> 1, e: horizon.e.wrapping_add(1) };
        }
        let horizon = Float { c: -horizon.c, ..horizon }.clip();
        self.raster_secant = Float { c: cos_c, e: 0 }.inverse();
        [center, horizon, self.ground[0], self.ground[1]]
    }

    /// Escala do chão em uma linha da tela, na horizontal e na vertical.
    fn scales(&self, line: i16, exponent: i16, secant: Float) -> [i16; 2] {
        let below = mul16(line, self.sin_zenith).wrapping_add(self.offset);
        let inverse = Float { c: below, e: exponent }.inverse();
        let e = inverse.e.wrapping_add(self.height.e);
        let c = mul16(inverse.c, self.height.c);
        let across = Float::new(c, e).clip();
        let along = Float::new(mul16(c, secant.c), e.wrapping_add(secant.e)).clip();
        [across, along]
    }

    /// Comando 0A: matriz do modo 7 para uma linha.
    fn raster(&self, line: i16) -> [i16; 4] {
        let [across, along] = self.scales(line, 7, self.raster_secant);
        [
            mul16(across, self.cos_azimuth),
            mul(along.into(), -i32::from(self.sin_azimuth)) as i16,
            mul16(across, self.sin_azimuth),
            mul16(along, self.cos_azimuth),
        ]
    }

    /// Comando 0E: ponto do chão que aparece em um ponto da tela.
    fn target(&self, h: i16, v: i16) -> [i16; 2] {
        let [across, along] = self.scales(v, 8, self.secant);
        let across = mul16(across, h << 8);
        let along = mul16(along, v << 8);
        let x = self.ground[0].wrapping_add(mul16(across, self.cos_azimuth));
        let y = self.ground[1].wrapping_sub(mul16(across, self.sin_azimuth));
        [
            x.wrapping_add(mul(along.into(), -i32::from(self.sin_azimuth)) as i16),
            y.wrapping_add(mul16(along, self.cos_azimuth)),
        ]
    }

    /// Comando 06: posição na tela e tamanho de um objeto do mundo.
    fn project(&self, point: [i16; 3]) -> [i16; 3] {
        // Os três eixos no mesmo expoente, com um bit de folga para as somas.
        let parts =
            [0, 1, 2].map(|i| Float::from_product(i32::from(point[i]) - i32::from(self.middle[i])));
        let common = parts.iter().map(|part| part.e - 1).min().unwrap_or(0);
        let point = parts.map(|part| align(part.c >> 1, part.e - 1 - common));
        let shift = 16 - common;

        // Distância do olho ao plano do objeto.
        let depth = [0, 1, 2]
            .into_iter()
            .fold(0_i16, |sum, i| sum.wrapping_sub(mul16(point[i], self.normal[i])));
        let depth = i32::from(depth);
        let depth = if shift >= 0 { depth << shift } else { depth >> -shift };
        let depth = if depth == -1 { 0 } else { depth >> 1 };
        let depth = Float::from_product(i32::from(self.screen as u16).wrapping_add(depth));
        let depth_e = 15 - depth.e;
        let inverse = Float { c: depth.c, e: 0 }.inverse();
        let scale = mul16(inverse.c, self.screen_scale.c);
        let base = self.screen_scale.e.wrapping_sub(depth_e);

        let place = |axis: [i16; 3]| {
            let value = mul16(dot(point, axis), scale);
            Float::new(value, base.wrapping_add(shift)).clip()
        };
        let size = Float::new(scale, inverse.e.wrapping_add(base).wrapping_sub(7)).clip();
        [place(self.right), place(self.up), size]
    }
}

// --- Conversa com a CPU ---------------------------------------------------

/// Onde o chip aparece: `None` se não for nele, `Some(true)` se for o registrador
/// de estado.
pub fn map(addr: u32, mapping: Mapping, rom_size: usize) -> Option<bool> {
    let (bank, offset) = (addr >> 16 & 0x7f, addr & 0xffff);
    match mapping {
        Mapping::HiRom | Mapping::ExHiRom => {
            (bank < 0x20 && offset & 0xe000 == 0x6000).then_some(offset & 0x1000 != 0)
        }
        // Com mais de 1 MB, a ROM ocupa os bancos em que ele costuma ficar.
        _ if rom_size > 0x10_0000 => {
            (bank & 0x70 == 0x60 && offset < 0x8000).then_some(offset & 0x4000 != 0)
        }
        _ => (bank & 0x60 == 0x20 && offset >= 0x8000).then_some(offset & 0x4000 != 0),
    }
}

/// Palavras que um comando recebe e devolve. Vários códigos se repetem.
fn lengths(command: u8) -> (u16, u16) {
    match command {
        0x00 | 0x20 => (2, 1),
        0x10 | 0x30 | 0x04 | 0x24 | 0x0e | 0x1e | 0x2e | 0x3e => (2, 2),
        0x01 | 0x05 | 0x11 | 0x15 | 0x21 | 0x25 | 0x31 | 0x35 => (4, 0),
        0x02 | 0x12 | 0x22 | 0x32 => (7, 4),
        0x08 | 0x0c | 0x2c => (3, 2),
        0x18 | 0x38 => (4, 1),
        0x28 | 0x0b | 0x1b | 0x2b | 0x3b => (3, 1),
        0x14 | 0x34 | 0x1c | 0x3c => (6, 3),
        0x0a => (1, 4),
        0x0f | 0x07 | 0x2f | 0x27 => (1, 1),
        0x17 | 0x1f | 0x37 | 0x3f => (1, 1024),
        // 03, 06, 09, 0D e as repetições deles.
        _ => (3, 3),
    }
}

/// Matriz de que um comando trata.
fn matrix(command: u8) -> usize {
    match command >> 4 {
        1 => 1,
        2 => 2,
        _ => 0,
    }
}

impl Default for Dsp1 {
    fn default() -> Self {
        Self {
            phase: Phase::Command,
            command: 0,
            status: READY | COMMAND,
            data: 0x80,
            count: 0,
            input: [0; 7],
            output: [0; 4],
            matrices: [[[0; 3]; 3]; 3],
            camera: Camera::default(),
        }
    }
}

impl Dsp1 {
    pub fn status(&self) -> u8 {
        self.status
    }

    /// O próximo byte, sem consumir.
    pub fn peek(&self) -> u8 {
        self.data.to_le_bytes()[usize::from(self.status & HIGH_BYTE != 0)]
    }

    pub fn read(&mut self) -> u8 {
        let value = self.peek();
        self.advance();
        value
    }

    pub fn write(&mut self, value: u8) {
        let mut bytes = self.data.to_le_bytes();
        bytes[usize::from(self.status & HIGH_BYTE != 0)] = value;
        self.data = u16::from_le_bytes(bytes);
        self.advance();
    }

    /// Um byte passou pelo registrador. O chip não sabe em que sentido.
    fn advance(&mut self) {
        if self.status & READY == 0 {
            return;
        }
        if self.phase == Phase::Command {
            match self.data as u8 {
                // Estes travam o chip até o reset.
                0x1a | 0x2a | 0x3a => self.status &= !READY,
                command @ 0..0x40 => {
                    (self.command, self.phase, self.count) = (command, Phase::Input, 0);
                    self.status &= !COMMAND;
                }
                _ => {}
            }
            return;
        }
        self.status ^= HIGH_BYTE;
        if self.status & HIGH_BYTE != 0 {
            return;
        }
        let (inputs, outputs) = lengths(self.command);
        if self.phase == Phase::Input {
            self.input[usize::from(self.count)] = self.data as i16;
            self.count += 1;
            if self.count < inputs {
                return;
            }
            self.run();
            self.count = 0;
            self.phase = Phase::Output;
        } else {
            self.count += 1;
        }
        if self.count == outputs && self.command == 0x0a && self.data != 0x8000 {
            // Segue de linha em linha, até a CPU escrever $8000.
            self.input[0] = self.input[0].wrapping_add(1);
            self.run();
            self.count = 0;
        }
        if self.count == outputs {
            self.phase = Phase::Command;
            self.status |= COMMAND;
            self.data = 0x80;
        } else {
            // O comando de teste que despeja a memória do chip devolve zeros.
            self.data = self.output.get(usize::from(self.count)).map_or(0, |&word| word as u16);
        }
    }

    fn run(&mut self) {
        let input = self.input;
        let [a, b, c, d, e, f, _] = input;
        let vector = [a, b, c];
        let index = matrix(self.command);
        let axes = &self.matrices[index];
        let columns = [0, 1, 2].map(|i| axes.map(|row| row[i]));
        let mut output = [0; 4];
        match self.command {
            0x00 => output[0] = mul16(a, b),
            0x20 => output[0] = mul16(a, b).wrapping_add(1),
            0x10 | 0x30 => {
                let inverse = Float { c: a, e: b }.inverse();
                output[..2].copy_from_slice(&[inverse.c, inverse.e]);
            }
            0x04 | 0x24 => output[..2].copy_from_slice(&[mul16(sin(a), b), mul16(cos(a), b)]),
            // Tamanho de um vetor: ao quadrado, comparado com um raio e exato.
            0x08 => {
                let square = sum_of_products(&[(a, a), (b, b), (c, c)]) << 1;
                output[..2].copy_from_slice(&[square as i16, (square >> 16) as i16]);
            }
            0x18 | 0x38 => {
                let square = sum_of_products(&[(a, a), (b, b), (c, c)]);
                let range = square.wrapping_sub(i32::from(d) * i32::from(d)) >> 15;
                output[0] = (range as i16).wrapping_add(i16::from(self.command == 0x38));
            }
            0x28 => output[0] = square_root(sum_of_products(&[(a, a), (b, b), (c, c)])),
            0x0c | 0x2c => output[..2].copy_from_slice(&rotate(a, b, c)),
            0x1c | 0x3c => {
                let [x, y] = rotate(a, d, e);
                let [z, x] = rotate(b, f, x);
                let [y, z] = rotate(c, y, z);
                output[..3].copy_from_slice(&[x, y, z]);
            }
            0x14 | 0x34 => output[..3].copy_from_slice(&gyrate(&input)),
            0x01 | 0x05 | 0x11 | 0x15 | 0x21 | 0x25 | 0x31 | 0x35 => {
                self.matrices[index] = attitude([a, b, c, d]);
            }
            0x0b | 0x1b | 0x2b | 0x3b => {
                let [x, y, z] = columns[0];
                output[0] = (sum_of_products(&[(a, x), (b, y), (c, z)]) >> 15) as i16;
            }
            // Do mundo para o objeto e do objeto para o mundo.
            0x0d | 0x09 | 0x1d | 0x19 | 0x2d | 0x29 | 0x3d | 0x39 => {
                output[..3].copy_from_slice(&columns.map(|column| dot(column, vector)));
            }
            0x03 | 0x13 | 0x23 | 0x33 => {
                output[..3].copy_from_slice(&axes.map(|row| dot(row, vector)));
            }
            0x02 | 0x12 | 0x22 | 0x32 => output = self.camera.set(&input),
            0x0a => output = self.camera.raster(a),
            0x0e | 0x1e | 0x2e | 0x3e => {
                output[..2].copy_from_slice(&self.camera.target(a, b));
            }
            0x06 | 0x16 | 0x26 | 0x36 => {
                output[..3].copy_from_slice(&self.camera.project(vector));
            }
            // Tamanho da memória do chip.
            0x2f | 0x27 => output[0] = 0x100,
            _ => {}
        }
        self.output = output;
    }
}

state_enum!(Phase { Command, Input, Output });
state!(Float { c, e });
state!(Camera {
    screen,
    screen_scale,
    normal,
    right,
    up,
    middle,
    ground,
    height,
    sin_azimuth,
    cos_azimuth,
    sin_zenith,
    offset,
    secant,
    raster_secant
});
state!(Dsp1 { phase, command, status, data, count, input, output, matrices, camera });
