//! Teclado e controle, tanto para o jogo quanto para navegar nos menus.

use std::collections::HashMap;
use std::mem;
use std::time::{Duration, Instant};

use eframe::egui::{InputState, Key};
use gilrs::{Axis, Button, EventType, GamepadId, Gilrs};
use snes_core::io::button;

/// Botões configuráveis: nome, bit e tecla de fábrica.
pub const ACTIONS: [(&str, u16, Key); 12] = [
    ("Cima", button::UP, Key::ArrowUp),
    ("Baixo", button::DOWN, Key::ArrowDown),
    ("Esquerda", button::LEFT, Key::ArrowLeft),
    ("Direita", button::RIGHT, Key::ArrowRight),
    ("B", button::B, Key::Z),
    ("A", button::A, Key::X),
    ("Y", button::Y, Key::A),
    ("X", button::X, Key::S),
    ("L", button::L, Key::Q),
    ("R", button::R, Key::W),
    ("Start", button::START, Key::Enter),
    ("Select", button::SELECT, Key::Backspace),
];

/// Teclas do próprio programa, que não podem ser dadas a um botão.
pub const RESERVED: [Key; 7] = [Key::Escape, Key::Tab, Key::F5, Key::F8, Key::F9, Key::F11, Key::P];

/// Pela posição física: o botão de baixo é o B, o da direita é o A.
const PAD: [(Button, u16); 12] = [
    (Button::DPadUp, button::UP),
    (Button::DPadDown, button::DOWN),
    (Button::DPadLeft, button::LEFT),
    (Button::DPadRight, button::RIGHT),
    (Button::South, button::B),
    (Button::East, button::A),
    (Button::West, button::Y),
    (Button::North, button::X),
    (Button::LeftTrigger, button::L),
    (Button::RightTrigger, button::R),
    (Button::Start, button::START),
    (Button::Select, button::SELECT),
];

const STICK_THRESHOLD: f32 = 0.5;
/// Tempo até o estado de um controle recém-visto se assentar.
const SETTLE: Duration = Duration::from_millis(500);
/// Start e Select juntos por este tempo abrem o menu do jogo, para controles
/// sem L3 e R3. Um toque curto continua sendo do jogo.
const MENU_HOLD: Duration = Duration::from_millis(900);
const REPEAT_DELAY: Duration = Duration::from_millis(380);
const REPEAT_INTERVAL: Duration = Duration::from_millis(110);

/// Um controle conectado.
///
/// Alguns adaptadores e manches informam um eixo ou botão preso no máximo, o que
/// faria o personagem andar sozinho. Por isso cada entrada só passa a valer
/// depois de vista em repouso.
struct Pad {
    since: Instant,
    trusted: u32,
}

impl Pad {
    /// Cada bit de `active` é uma entrada; devolve as que valem.
    fn filter(&mut self, active: u32, now: Instant) -> u32 {
        if now.duration_since(self.since) < SETTLE {
            return 0;
        }
        self.trusted |= !active;
        active & self.trusted
    }
}

/// Comandos de menu deste quadro.
#[derive(Clone, Copy, Default)]
pub struct Nav {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub accept: bool,
    pub back: bool,
    /// Põe ou tira da minha lista.
    pub favorite: bool,
    /// Abre o menu durante o jogo.
    pub menu: bool,
    /// Seção anterior e seguinte.
    pub previous: bool,
    pub next: bool,
}

pub struct Input {
    /// `None` se o sistema não oferecer suporte a controles.
    gamepads: Option<Gilrs>,
    pads: HashMap<GamepadId, Pad>,
    /// Botões do controle agora e no quadro anterior.
    held: u16,
    before: u16,
    /// Os dois direcionais analógicos apertados, agora e antes.
    sticks: bool,
    sticks_before: bool,
    repeat_at: Instant,
    menu_since: Option<Instant>,
    /// O jogo só recebe botões depois que os do menu forem soltos.
    waiting_release: bool,
}

impl Input {
    pub fn new() -> Self {
        Self {
            gamepads: Gilrs::new().ok(),
            pads: HashMap::new(),
            held: 0,
            before: 0,
            sticks: false,
            sticks_before: false,
            repeat_at: Instant::now(),
            menu_since: None,
            waiting_release: false,
        }
    }

    pub fn has_gamepad(&self) -> bool {
        !self.pads.is_empty()
    }

    /// Lê os controles. Chamar uma vez por quadro, antes das outras.
    pub fn poll(&mut self, enabled: bool) {
        self.before = self.held;
        self.held = 0;
        self.sticks_before = mem::take(&mut self.sticks);
        let now = Instant::now();
        let Some(gilrs) = &mut self.gamepads else { return };
        while let Some(event) = gilrs.next_event() {
            if event.event == EventType::Disconnected {
                self.pads.remove(&event.id);
            }
        }
        for (id, gamepad) in gilrs.gamepads() {
            let (x, y) = (gamepad.value(Axis::LeftStickX), gamepad.value(Axis::LeftStickY));
            let stick = [
                (x < -STICK_THRESHOLD, button::LEFT),
                (x > STICK_THRESHOLD, button::RIGHT),
                (y > STICK_THRESHOLD, button::UP),
                (y < -STICK_THRESHOLD, button::DOWN),
            ];
            let sources = PAD.map(|(source, bit)| (gamepad.is_pressed(source), bit));
            let sources = || sources.iter().chain(&stick).enumerate();
            let active = sources().fold(0, |mask, (i, &(on, _))| mask | u32::from(on) << i);
            let pad = self.pads.entry(id).or_insert(Pad { since: now, trusted: 0 });
            let valid = pad.filter(active, now);
            if enabled {
                self.sticks |=
                    gamepad.is_pressed(Button::LeftThumb) && gamepad.is_pressed(Button::RightThumb);
                for (_, &(_, bit)) in sources().filter(|(i, _)| valid >> i & 1 != 0) {
                    self.held |= bit;
                }
            }
        }
    }

    /// Comandos de menu, do teclado e do controle.
    pub fn nav(&mut self, keyboard: &InputState, typing: bool) -> Nav {
        let now = Instant::now();
        let mut pressed = self.held & !self.before;
        const ARROWS: u16 = button::UP | button::DOWN | button::LEFT | button::RIGHT;
        if pressed != 0 {
            self.repeat_at = now + REPEAT_DELAY;
        } else if self.held & ARROWS != 0 && now >= self.repeat_at {
            self.repeat_at = now + REPEAT_INTERVAL;
            pressed = self.held & ARROWS;
        }
        let both = button::START | button::SELECT;
        let menu = if self.held & both == both {
            let since = *self.menu_since.get_or_insert(now);
            now.duration_since(since) >= MENU_HOLD
        } else {
            self.menu_since = None;
            false
        };
        if menu {
            // Só uma vez por aperto.
            self.menu_since = Some(now + Duration::from_secs(3600));
        }
        let key = |key| !typing && keyboard.key_pressed(key);
        let pad = |bits: u16| pressed & bits != 0;
        Nav {
            up: key(Key::ArrowUp) || pad(button::UP),
            down: key(Key::ArrowDown) || pad(button::DOWN),
            left: key(Key::ArrowLeft) || pad(button::LEFT),
            right: key(Key::ArrowRight) || pad(button::RIGHT),
            accept: key(Key::Enter) || pad(button::B | button::START),
            back: keyboard.key_pressed(Key::Escape) || pad(button::A),
            favorite: key(Key::F) || pad(button::X | button::Y),
            menu: keyboard.key_pressed(Key::Escape) || menu || self.sticks && !self.sticks_before,
            previous: keyboard.key_pressed(Key::PageUp) || pad(button::L),
            next: keyboard.key_pressed(Key::PageDown) || pad(button::R),
        }
    }

    pub fn wait_release(&mut self) {
        self.waiting_release = true;
    }

    /// Botões do SNES apertados.
    pub fn buttons(&mut self, keyboard: &InputState, keys: &[Key]) -> u16 {
        let pressed = ACTIONS.iter().zip(keys).filter(|(_, key)| keyboard.key_down(**key));
        let held = pressed.fold(self.held, |held, ((_, bit, _), _)| held | bit);
        if self.waiting_release && held != 0 {
            return 0;
        }
        self.waiting_release = false;
        without_opposites(held)
    }
}

/// Teclas da configuração; as que faltarem ou forem inválidas voltam às de fábrica.
pub fn keys_from_names(names: &[String]) -> Vec<Key> {
    let saved = |i: usize| names.get(i).and_then(|name| Key::from_name(name));
    ACTIONS.iter().enumerate().map(|(i, action)| saved(i).unwrap_or(action.2)).collect()
}

/// O direcional real não permite lados opostos, e alguns jogos quebram com isso.
fn without_opposites(mut held: u16) -> u16 {
    for pair in [button::LEFT | button::RIGHT, button::UP | button::DOWN] {
        if held & pair == pair {
            held &= !pair;
        }
    }
    held
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entrada_presa_e_ignorada_ate_ser_solta() {
        let since = Instant::now();
        let mut pad = Pad { since, trusted: 0 };
        assert_eq!(pad.filter(0, since), 0);
        let now = since + SETTLE;
        assert_eq!(pad.filter(0b10, now), 0);
        assert_eq!(pad.filter(0b11, now), 0b01, "as outras entradas funcionam");
        pad.filter(0, now);
        assert_eq!(pad.filter(0b10, now), 0b10, "volta a valer depois de solta");
    }

    #[test]
    fn teclas_salvas_e_de_fabrica() {
        let names = vec!["I".to_owned(), "não existe".to_owned()];
        let keys = keys_from_names(&names);
        assert_eq!(keys.len(), ACTIONS.len());
        assert_eq!((keys[0], keys[1]), (Key::I, Key::ArrowDown));
    }
}
