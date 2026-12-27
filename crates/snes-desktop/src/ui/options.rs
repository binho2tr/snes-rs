//! Configurações, separadas por seção, e o perfil. Tudo funciona com mouse,
//! teclado e controle.

use std::path::Path;

use eframe::egui::{
    Align2, Color32, CornerRadius, Event, Id, Key, Pos2, Rect, Sense, Slider, TextEdit,
    TextureHandle, Ui, Vec2, ViewportCommand, pos2, vec2,
};

use super::app::{HEADER_HEIGHT, MARGIN, Screen, Shared};
use super::home::duration;
use super::theme;
use crate::input::{ACTIONS, Nav, RESERVED};
use crate::store::{self, Config, CoverStyle, Language, Scale, TextSize};
use crate::video::{Filter, Look, Mask, Pixels, Signal};
use crate::{catalog, library, states};

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Language,
    TextSize,
    Preview,
    Resume,
    Quit,
    Fullscreen,
    Scale,
    Fps,
    Filter,
    Signal,
    Pixels,
    Mask,
    Level(usize),
    Sound,
    Volume,
    Gamepads,
    Action(usize),
    DefaultKeys,
    Folder,
    Rescan,
    Download,
    Retry,
    Covers,
    RedoScreens,
    CoverFolder,
    SaveFolder,
    StateFolder,
    Photo,
    RemovePhoto,
    Name,
    Color,
}

struct Section {
    name: &'static str,
    items: &'static [Item],
    note: &'static str,
    /// Faz sentido abrir no meio de um jogo?
    in_game: bool,
}

const FILTERS: &str = "Filtros";
const FILTER_ITEMS: [Item; 12] = [
    Item::Filter,
    Item::Signal,
    Item::Pixels,
    Item::Level(0),
    Item::Mask,
    Item::Level(1),
    Item::Level(2),
    Item::Level(3),
    Item::Level(4),
    Item::Level(5),
    Item::Level(6),
    Item::Level(7),
];

/// Um ajuste que é um número: o nome, o máximo e onde fica.
type Level = (&'static str, f32, fn(&mut Look) -> &mut f32);
const LEVELS: [Level; 8] = [
    ("Linhas de varredura", 1.0, |look| &mut look.scanlines),
    ("Força da trama", 1.0, |look| &mut look.depth),
    ("Curvatura", 1.0, |look| &mut look.curve),
    ("Brilho em volta do claro", 1.0, |look| &mut look.glow),
    ("Rastro do quadro anterior", 1.0, |look| &mut look.blend),
    ("Brilho", 2.0, |look| &mut look.brightness),
    ("Contraste", 2.0, |look| &mut look.contrast),
    ("Saturação", 2.0, |look| &mut look.saturation),
];

const SECTIONS: [Section; 7] = [
    Section {
        name: "Geral",
        items: &[Item::Language, Item::TextSize, Item::Preview, Item::Resume, Item::Quit],
        note: concat!("snes-rs ", env!("CARGO_PKG_VERSION")),
        in_game: false,
    },
    Section {
        name: "Vídeo",
        items: &[Item::Fullscreen, Item::Scale, Item::Fps],
        note: "",
        in_game: true,
    },
    Section {
        name: FILTERS,
        items: &FILTER_ITEMS,
        note: "Mudar qualquer ajuste cria o filtro personalizado, a partir do que estava em uso.",
        in_game: true,
    },
    Section { name: "Áudio", items: &[Item::Sound, Item::Volume], note: "", in_game: true },
    Section {
        name: "Controles",
        items: &[
            Item::Gamepads,
            Item::Action(0),
            Item::Action(1),
            Item::Action(2),
            Item::Action(3),
            Item::Action(4),
            Item::Action(5),
            Item::Action(6),
            Item::Action(7),
            Item::Action(8),
            Item::Action(9),
            Item::Action(10),
            Item::Action(11),
            Item::DefaultKeys,
        ],
        note: "L3 e R3 juntos abrem o menu, no jogo e fora dele. No jogo, sem esses botões, \
               segure Start e Select. No teclado, é o Esc.",
        in_game: true,
    },
    Section {
        name: "Biblioteca",
        items: &[
            Item::Folder,
            Item::Rescan,
            Item::Download,
            Item::Retry,
            Item::Covers,
            Item::RedoScreens,
            Item::CoverFolder,
        ],
        note: "Fichas e caixas: libretro. Histórias: Wikipédia, sob a licença CC BY-SA. Tudo é \
               baixado uma vez e fica guardado no computador.",
        in_game: false,
    },
    Section {
        name: "Saves",
        items: &[Item::Resume, Item::SaveFolder, Item::StateFolder],
        note: "O save é o que o próprio jogo grava, como no cartucho. O estado guarda o momento \
               exato, em qualquer ponto. Ao restaurar um estado, o save que havia antes fica em \
               um arquivo .srm.antes.",
        in_game: true,
    },
];
const PROFILE: [Item; 4] = [Item::Photo, Item::RemovePhoto, Item::Name, Item::Color];

const ROW: f32 = 58.0;
const SIDEBAR: f32 = 210.0;

#[derive(Default)]
pub struct Options {
    section: usize,
    /// `None` com a seleção na lista de seções.
    selected: Option<usize>,
    scroll: f32,
    /// Botão à espera de uma tecla.
    capture: Option<usize>,
}

/// O que acontece com o item neste quadro.
#[derive(Clone, Copy, Default)]
struct Action {
    activate: bool,
    /// -1 ou 1, pelas setas laterais.
    step: i32,
}

impl Options {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Esperando uma tecla: a navegação fica suspensa.
    pub fn capturing(&self) -> bool {
        self.capture.is_some()
    }

    pub fn show(&mut self, ui: &mut Ui, shared: &mut Shared, nav: &mut Nav) {
        let waiting = self.capture.is_some();
        self.capture_key(ui, shared);
        if waiting {
            *nav = Nav::default();
        }
        if shared.screen == Screen::Profile {
            self.show_profile(ui, shared, nav);
        } else {
            self.show_settings(ui, shared, nav);
        }
    }

    fn leave(shared: &mut Shared) {
        shared.screen = if shared.in_game { Screen::Player } else { Screen::Home };
    }

    // --- Configurações ----------------------------------------------------

    fn show_settings(&mut self, ui: &mut Ui, shared: &mut Shared, nav: &mut Nav) {
        let sections: Vec<_> = SECTIONS.iter().filter(|s| s.in_game || !shared.in_game).collect();
        self.section = self.section.min(sections.len() - 1);
        let mut action = Action::default();
        let mut moved = false;
        if shared.header.is_none() {
            let before = self.section;
            if nav.previous {
                self.section = self.section.saturating_sub(1);
            }
            if nav.next {
                self.section = (self.section + 1).min(sections.len() - 1);
            }
            let items = sections[self.section].items;
            match self.selected {
                None => {
                    if nav.back {
                        return Self::leave(shared);
                    }
                    if nav.up && self.section > 0 {
                        self.section -= 1;
                    } else if nav.up && !shared.in_game {
                        shared.header = Some(3);
                    }
                    if nav.down {
                        self.section = (self.section + 1).min(sections.len() - 1);
                    }
                    if nav.right || nav.accept {
                        self.selected = Some(0);
                    }
                }
                Some(selected) => {
                    if nav.up && selected > 0 {
                        (self.selected, moved) = (Some(selected - 1), true);
                    }
                    if nav.down && selected + 1 < items.len() {
                        (self.selected, moved) = (Some(selected + 1), true);
                    }
                    action.activate = nav.accept;
                    action.step = i32::from(nav.right) - i32::from(nav.left);
                    // Para a esquerda, onde não há o que ajustar, volta às seções.
                    if nav.back || nav.left && !items[selected].adjusts() {
                        (self.selected, action) = (None, Action::default());
                    }
                }
            }
            if before != self.section {
                self.scroll = 0.0;
                self.selected = self.selected.map(|_| 0);
                action = Action::default();
            }
        }
        if !shared.in_game {
            shared.show_header(ui, nav);
        }

        let screen = ui.ctx().content_rect();
        let width = (screen.width() - MARGIN * 2.0).min(1080.0);
        let left = screen.center().x - width / 2.0;
        let top = screen.top() + if shared.in_game { 26.0 } else { HEADER_HEIGHT + 12.0 };
        let font = theme::title(40.0);
        ui.painter().text(pos2(left, top), Align2::LEFT_TOP, "Configurações", font, theme::TEXT);
        let top = top + 74.0;

        for (index, section) in sections.iter().enumerate() {
            let corner = pos2(left, top + index as f32 * 46.0);
            let rect = Rect::from_min_size(corner, vec2(SIDEBAR - 24.0, 42.0));
            let response = ui.interact(rect, Id::unique(("seção", index)), Sense::CLICK);
            if response.clicked() {
                (self.section, self.selected, self.scroll) = (index, None, 0.0);
                shared.header = None;
            }
            let current = index == self.section;
            let focused = current && self.selected.is_none() && shared.header.is_none();
            if focused {
                ui.painter().rect_filled(rect, CornerRadius::same(7), theme::TEXT);
            } else if current {
                ui.painter().rect_filled(rect, CornerRadius::same(7), theme::SURFACE);
            }
            let color = match (focused, current || response.hovered()) {
                (true, _) => theme::BACKGROUND,
                (_, true) => theme::TEXT,
                _ => theme::MUTED,
            };
            let point = pos2(rect.left() + 16.0, rect.center().y);
            let font = if current { theme::strong(18.0) } else { theme::body(18.0) };
            ui.painter().text(point, Align2::LEFT_CENTER, section.name, font, color);
        }

        let list = Rect::from_min_max(
            pos2(left + SIDEBAR, top - 8.0),
            pos2(left + width, screen.bottom()),
        );
        let section = sections[self.section];
        let mut list = list;
        if section.name == FILTERS {
            let sample = Rect::from_min_size(
                list.min + vec2(0.0, 8.0),
                vec2(list.width(), (list.height() * 0.42).min(330.0)),
            );
            show_sample(ui, shared, sample);
            list.min.y = sample.bottom() + 12.0;
        }
        self.show_items(ui, shared, section.items, section.note, list, action, moved);
        if shared.in_game {
            let point = screen.right_top() + vec2(-MARGIN, 42.0);
            let font = theme::body(16.0);
            ui.painter().text(point, Align2::RIGHT_CENTER, "Esc volta ao jogo", font, theme::MUTED);
        }
    }

    /// Os filtros em uma coluna sobre o jogo. Devolve `false` ao fechar.
    pub fn show_filters(&mut self, ui: &mut Ui, shared: &mut Shared, nav: Nav) -> bool {
        if nav.back || nav.menu {
            return false;
        }
        let selected = self.selected.unwrap_or(0);
        let next = match nav {
            Nav { up: true, .. } => selected.saturating_sub(1),
            Nav { down: true, .. } => (selected + 1).min(FILTER_ITEMS.len() - 1),
            _ => selected,
        };
        self.selected = Some(next);
        let action =
            Action { activate: nav.accept, step: i32::from(nav.right) - i32::from(nav.left) };
        let screen = ui.ctx().content_rect();
        let panel = Rect::from_min_size(
            screen.min,
            vec2((screen.width() * 0.4).clamp(360.0, 460.0), screen.height()),
        );
        ui.painter().rect_filled(panel, CornerRadius::ZERO, Color32::from_black_alpha(225));
        let corner = panel.min + vec2(34.0, 24.0);
        let font = theme::title(30.0);
        ui.painter().text(corner, Align2::LEFT_TOP, "Filtros de vídeo", font, theme::TEXT);
        let list = Rect::from_min_max(panel.min + vec2(16.0, 76.0), panel.max - vec2(16.0, 0.0));
        self.show_items(ui, shared, &FILTER_ITEMS, "", list, action, next != selected);
        true
    }

    fn show_profile(&mut self, ui: &mut Ui, shared: &mut Shared, nav: &mut Nav) {
        let mut action = Action::default();
        if shared.header.is_none() {
            let selected = self.selected.unwrap_or(0);
            self.selected = Some(selected);
            if nav.back {
                return Self::leave(shared);
            }
            if nav.up {
                if selected == 0 {
                    shared.header = Some(4);
                } else {
                    self.selected = Some(selected - 1);
                }
            }
            if nav.down {
                self.selected = Some((selected + 1).min(PROFILE.len() - 1));
            }
            action.activate = nav.accept;
            action.step = i32::from(nav.right) - i32::from(nav.left);
        }
        shared.show_header(ui, nav);
        let screen = ui.ctx().content_rect();
        let width = (screen.width() - MARGIN * 2.0).min(1080.0);
        let left = screen.center().x - width / 2.0;
        let top = screen.top() + HEADER_HEIGHT + 12.0;
        ui.painter().text(
            pos2(left, top),
            Align2::LEFT_TOP,
            "Perfil",
            theme::title(40.0),
            theme::TEXT,
        );
        profile_card(ui, shared, pos2(left, top + 74.0));
        let list =
            Rect::from_min_max(pos2(left + 270.0, top + 80.0), pos2(left + width, screen.bottom()));
        self.show_items(ui, shared, &PROFILE, "", list, action, false);
    }

    // --- Itens ------------------------------------------------------------

    #[expect(clippy::too_many_arguments)]
    fn show_items(
        &mut self,
        ui: &mut Ui,
        shared: &mut Shared,
        items: &[Item],
        note: &str,
        list: Rect,
        action: Action,
        moved: bool,
    ) {
        let note = (!note.is_empty()).then(|| {
            let width = list.width() - 36.0;
            theme::paragraph(ui.painter(), note, 15.5, theme::MUTED, width)
        });
        let note_height = note.as_ref().map_or(0.0, |note| note.size().y + 50.0);
        let total = items.len() as f32 * ROW + note_height;
        if ui.rect_contains_pointer(list) {
            self.scroll -= ui.input(|i| i.smooth_scroll_delta().y);
        }
        if moved && let Some(selected) = self.selected {
            let top = selected as f32 * ROW;
            self.scroll = self.scroll.min(top - ROW).max(top + ROW * 2.0 - list.height());
        }
        self.scroll = self.scroll.clamp(0.0, (total - list.height()).max(0.0));

        let previous_clip = ui.clip_rect();
        ui.set_clip_rect(list);
        for (index, &item) in items.iter().enumerate() {
            let y = list.top() + index as f32 * ROW - self.scroll;
            if y + ROW < list.top() || y > list.bottom() {
                continue;
            }
            let rect = Rect::from_min_size(pos2(list.left(), y), vec2(list.width(), ROW));
            let id = Id::unique(("opção", self.section, index));
            let response = ui.interact(rect.intersect(list), id, Sense::CLICK);
            if response.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                self.selected = Some(index);
                shared.header = None;
            }
            let selected = self.selected == Some(index) && shared.header.is_none();
            if selected {
                let inner = rect.shrink2(vec2(0.0, 2.0));
                ui.painter().rect_filled(inner, CornerRadius::same(8), theme::SURFACE);
            }
            let mut mine = if selected { action } else { Action::default() };
            mine.activate |= response.clicked();
            self.show_item(ui, shared, item, rect, mine);
        }
        if let Some(note) = note {
            let y = list.top() + items.len() as f32 * ROW + 18.0 - self.scroll;
            ui.painter().galley(pos2(list.left() + 18.0, y), note, theme::MUTED);
        }
        ui.set_clip_rect(previous_clip);
    }

    fn show_item(&mut self, ui: &mut Ui, shared: &mut Shared, item: Item, rect: Rect, act: Action) {
        let mut changed = false;
        let config = &mut shared.store.config;
        let (label, value) = match item {
            Item::Language => {
                let options =
                    [(Language::Portuguese, "Português (Brasil)"), (Language::English, "English")];
                changed = choose(&mut config.language, &options, act);
                ("Idioma das histórias", Value::Text(chosen(config.language, &options)))
            }
            Item::TextSize => {
                let options = [
                    (TextSize::Normal, "Normal"),
                    (TextSize::Large, "Grande"),
                    (TextSize::Larger, "Maior"),
                ];
                changed = choose(&mut config.text_size, &options, act);
                ("Tamanho da interface", Value::Text(chosen(config.text_size, &options)))
            }
            Item::Preview => {
                changed = toggle(&mut config.preview, act);
                ("Demonstração do jogo em destaque", Value::Switch(config.preview))
            }
            Item::Resume => {
                changed = toggle(&mut config.resume, act);
                ("Guardar ao sair e continuar de onde parou", Value::Switch(config.resume))
            }
            Item::Quit => ("Fechar o snes-rs", Value::None),
            Item::Fullscreen => {
                changed = toggle(&mut config.fullscreen, act);
                ("Tela cheia (F11)", Value::Switch(config.fullscreen))
            }
            Item::Scale => {
                let options = [
                    (Scale::Tv, "Proporção da TV (4:3)"),
                    (Scale::Whole, "Pixels inteiros"),
                    (Scale::Stretch, "Esticar na janela"),
                ];
                changed = choose(&mut config.scale, &options, act);
                ("Tamanho da imagem", Value::Text(chosen(config.scale, &options)))
            }
            Item::Filter => {
                let options = Filter::ALL;
                changed = choose(&mut config.filter, &options, act);
                ("Filtro", Value::Text(chosen(config.filter, &options)))
            }
            Item::Signal => {
                let options = [
                    (Signal::Rgb, "RGB"),
                    (Signal::SVideo, "S-Video"),
                    (Signal::Composite, "Composto"),
                    (Signal::Antenna, "Antena"),
                ];
                let mut look = config.look();
                if choose(&mut look.signal, &options, act) {
                    customize(config, look);
                    changed = true;
                }
                ("Cabo", Value::Text(chosen(look.signal, &options)))
            }
            Item::Pixels => {
                let options = [
                    (Pixels::Sharp, "Nítidos"),
                    (Pixels::Even, "Uniformes"),
                    (Pixels::Smooth, "Suaves"),
                    (Pixels::Scale2x, "Scale2x"),
                    (Pixels::Xbr, "xBR"),
                ];
                let mut look = config.look();
                if choose(&mut look.pixels, &options, act) {
                    customize(config, look);
                    changed = true;
                }
                ("Pixels", Value::Text(chosen(look.pixels, &options)))
            }
            Item::Mask => {
                let options = [
                    (Mask::None, "Nenhuma"),
                    (Mask::Aperture, "Colunas (Trinitron)"),
                    (Mask::Slot, "Fendas"),
                    (Mask::Dots, "Pontos"),
                    (Mask::Lcd, "LCD"),
                ];
                let mut look = config.look();
                if choose(&mut look.mask, &options, act) {
                    customize(config, look);
                    changed = true;
                }
                ("Trama da tela", Value::Text(chosen(look.mask, &options)))
            }
            Item::Level(index) => {
                let (label, limit, field) = LEVELS[index];
                let mut look = config.look();
                let level = field(&mut look);
                if act.step != 0 {
                    *level = step(*level, act.step, limit);
                    customize(config, look);
                    changed = true;
                }
                (label, Value::Level(*field(&mut look), limit))
            }
            Item::Fps => {
                changed = toggle(&mut config.show_fps, act);
                ("Mostrar quadros por segundo", Value::Switch(config.show_fps))
            }
            Item::Sound => {
                changed = toggle(&mut config.sound, act);
                ("Som", Value::Switch(config.sound))
            }
            Item::Volume => {
                if act.step != 0 {
                    config.volume = step(config.volume, act.step, 1.0);
                    changed = true;
                }
                ("Volume", Value::Level(config.volume, 1.0))
            }
            Item::Gamepads => {
                changed = toggle(&mut config.gamepads, act);
                ("Usar controles USB", Value::Switch(config.gamepads))
            }
            Item::Action(index) => {
                if act.activate {
                    self.capture = Some(index);
                    ui.ctx().request_repaint();
                }
                let text = if self.capture == Some(index) {
                    "Aperte uma tecla (Esc cancela)".into()
                } else {
                    key_name(shared.keys[index])
                };
                (ACTIONS[index].0, Value::Text(text))
            }
            Item::DefaultKeys => ("Voltar às teclas de fábrica", Value::None),
            Item::Folder => {
                let folder = config.roms.as_ref().map(|path| path.display().to_string());
                ("Pasta das ROMs", Value::Text(folder.unwrap_or("Escolher".into())))
            }
            Item::Rescan => {
                ("Procurar jogos novos", Value::Text(format!("{} jogos", shared.games.len())))
            }
            Item::Download => {
                changed = toggle(&mut config.download, act);
                ("Baixar da internet caixas, fichas e histórias", Value::Switch(config.download))
            }
            Item::Retry => {
                let (boxes, texts) = shared.catalog.as_ref().map_or((0, 0), |c| c.remaining());
                let text = match boxes.max(texts) {
                    0 => format!("{} caixas, {} textos", shared.boxes.len(), shared.with_text()),
                    left => format!("Baixando, faltam {left}"),
                };
                ("Tentar de novo o que não foi encontrado", Value::Text(text))
            }
            Item::Covers => {
                let options =
                    [(CoverStyle::Box, "Caixa do jogo"), (CoverStyle::Screen, "Tela do jogo")];
                changed = choose(&mut config.covers, &options, act);
                ("Capas nas fileiras", Value::Text(chosen(config.covers, &options)))
            }
            Item::RedoScreens => ("Refazer as telas dos jogos", Value::None),
            Item::CoverFolder => (
                "Abrir a pasta das suas próprias capas",
                Value::Text(show(&library::custom_folder())),
            ),
            Item::SaveFolder => ("Abrir a pasta dos saves", Value::Text(show(&saves()))),
            Item::StateFolder => {
                ("Abrir a pasta dos estados", Value::Text(show(&states::folder())))
            }
            Item::Photo => ("Escolher foto", Value::None),
            Item::RemovePhoto => {
                let state = if shared.photo.is_some() { "" } else { "Sem foto" };
                ("Remover foto", Value::Text(state.into()))
            }
            Item::Name => ("Nome", Value::Name),
            Item::Color => {
                let color = &mut shared.store.profile.color;
                if act.activate || act.step != 0 {
                    let count = theme::AVATARS.len() as i32;
                    let step = if act.activate { 1 } else { act.step };
                    *color = (*color as i32 + step).rem_euclid(count) as usize;
                    changed = true;
                }
                ("Cor do avatar sem foto", Value::Color(*color))
            }
        };
        if changed {
            shared.save();
            if item == Item::Download {
                shared.start_catalog(ui.ctx());
            }
        }
        if let Some(level) = self.draw_item(ui, shared, label, value, rect, act) {
            // Arrastado com o mouse.
            let config = &mut shared.store.config;
            if let Item::Level(index) = item {
                let mut look = config.look();
                *LEVELS[index].2(&mut look) = level;
                customize(config, look);
            } else {
                config.volume = level;
            }
        }
        if act.activate {
            self.run(ui, shared, item);
        }
    }

    /// Devolve o novo valor, se a barra foi arrastada.
    fn draw_item(
        &self,
        ui: &mut Ui,
        shared: &mut Shared,
        label: &str,
        value: Value,
        rect: Rect,
        act: Action,
    ) -> Option<f32> {
        let mut dragged = None;
        let y = rect.center().y;
        let font = theme::body(18.0);
        let point = pos2(rect.left() + 18.0, y);
        let used = ui.painter().text(point, Align2::LEFT_CENTER, label, font, theme::TEXT).right();
        let right = rect.right() - 18.0;
        match value {
            Value::None => {}
            Value::Text(text) => {
                let font = theme::body(17.0);
                let room = right - used - 24.0;
                let galley = theme::wrapped(ui.painter(), &text, font, theme::MUTED, room, 1);
                let corner = pos2(right - galley.size().x, y - galley.size().y / 2.0);
                ui.painter().galley(corner, galley, theme::MUTED);
            }
            Value::Switch(on) => switch(ui, pos2(right, y), on),
            Value::Color(index) => {
                let color = theme::AVATARS[index % theme::AVATARS.len()];
                ui.painter().circle_filled(pos2(right - 13.0, y), 13.0, color);
            }
            Value::Level(mut level, limit) => {
                let percent = format!("{:.0}%", level * 100.0);
                let font = theme::body(17.0);
                let point = pos2(right, y);
                ui.painter().text(point, Align2::RIGHT_CENTER, percent, font, theme::MUTED);
                let start = right - if rect.width() < 600.0 { 176.0 } else { 290.0 };
                let area = Rect::from_min_max(pos2(start, y - 10.0), pos2(right - 62.0, y + 10.0));
                ui.style_mut().spacing.slider_width = area.width();
                ui.visuals_mut().selection.bg_fill = theme::ACCENT;
                ui.visuals_mut().slider_trailing_fill = true;
                let response = ui.put(area, Slider::new(&mut level, 0.0..=limit).show_value(false));
                response.surrender_focus();
                dragged = response.changed().then_some(level);
                if response.drag_stopped() || response.clicked() {
                    shared.save();
                }
            }
            Value::Name => {
                let area = Rect::from_min_max(pos2(right - 260.0, y - 18.0), pos2(right, y + 18.0));
                ui.painter().rect_filled(area, CornerRadius::same(6), theme::RAISED);
                let edit = TextEdit::singleline(&mut shared.store.profile.name)
                    .frame(eframe::egui::Frame::NONE)
                    .font(theme::body(17.0))
                    .text_color(theme::TEXT)
                    .char_limit(24);
                let response = ui.put(area.shrink2(vec2(12.0, 6.0)), edit);
                if act.activate {
                    response.request_focus();
                }
                if response.lost_focus() {
                    shared.save();
                }
            }
        }
        dragged
    }

    fn run(&mut self, ui: &Ui, shared: &mut Shared, item: Item) {
        let ctx = ui.ctx();
        match item {
            Item::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
            Item::DefaultKeys => {
                shared.keys = ACTIONS.map(|action| action.2).to_vec();
                self.save_keys(shared);
                shared.toast("Teclas de fábrica restauradas");
            }
            Item::Folder => shared.choose_folder(ctx),
            Item::Rescan => {
                shared.open_library(ctx);
                let count = shared.games.len();
                shared.toast(format!("{count} jogos na biblioteca"));
            }
            Item::Retry => {
                catalog::forget_missing(&shared.games);
                shared.start_catalog(ctx);
            }
            Item::RedoScreens => {
                shared.covers = None; // Para de gravar antes de apagar
                match library::clear_cache() {
                    Ok(()) => shared.toast("Refazendo as telas"),
                    Err(error) => shared.toast(format!("Não consegui apagar as telas: {error}")),
                }
                shared.open_library(ctx);
            }
            Item::CoverFolder => open_folder(shared, &library::custom_folder()),
            Item::SaveFolder => open_folder(shared, &saves()),
            Item::StateFolder => open_folder(shared, &states::folder()),
            Item::Photo => shared.choose_photo(ctx),
            Item::RemovePhoto => shared.remove_photo(),
            _ => {}
        }
    }

    fn capture_key(&mut self, ui: &Ui, shared: &mut Shared) {
        let Some(action) = self.capture else { return };
        let pressed = ui.input(|i| {
            i.events.iter().find_map(|event| match event {
                Event::Key { key, pressed: true, repeat: false, .. } => Some(*key),
                _ => None,
            })
        });
        let Some(key) = pressed else { return };
        self.capture = None;
        if key == Key::Escape {
            return;
        }
        if RESERVED.contains(&key) {
            shared.toast(format!("{} já é usada pelo programa", key_name(key)));
            return;
        }
        // Se a tecla já tinha dono, os dois trocam.
        if let Some(owner) = shared.keys.iter().position(|&other| other == key) {
            shared.keys[owner] = shared.keys[action];
        }
        shared.keys[action] = key;
        self.save_keys(shared);
    }

    fn save_keys(&self, shared: &mut Shared) {
        let factory = shared.keys.iter().zip(ACTIONS).all(|(key, action)| *key == action.2);
        let names = shared.keys.iter().map(|key| key.name().to_owned()).collect();
        shared.store.config.keys = if factory { Config::default().keys } else { names };
        shared.save();
    }
}

enum Value {
    None,
    Text(String),
    Switch(bool),
    Color(usize),
    /// O número e o máximo.
    Level(f32, f32),
    Name,
}

impl Item {
    /// As setas laterais mudam o valor?
    fn adjusts(self) -> bool {
        matches!(
            self,
            Self::Language
                | Self::TextSize
                | Self::Scale
                | Self::Volume
                | Self::Covers
                | Self::Color
                | Self::Filter
                | Self::Signal
                | Self::Pixels
                | Self::Mask
                | Self::Level(_)
        )
    }
}

fn toggle(value: &mut bool, act: Action) -> bool {
    // Só o Enter: a seta para a esquerda volta às seções.
    if act.activate {
        *value = !*value;
    }
    act.activate
}

/// Guarda os ajustes como o filtro da pessoa.
fn customize(config: &mut Config, look: Look) {
    (config.custom, config.filter) = (look, Filter::Custom);
}

/// Anda de 5 em 5 por cento.
fn step(value: f32, by: i32, limit: f32) -> f32 {
    (((value * 20.0).round() + by as f32) / 20.0).clamp(0.0, limit)
}

/// Passa à opção vizinha. Devolve se mudou.
fn choose<T: Copy + PartialEq>(value: &mut T, options: &[(T, &str)], act: Action) -> bool {
    let step = if act.activate { 1 } else { act.step };
    if step == 0 {
        return false;
    }
    let now = options.iter().position(|(option, _)| option == value).unwrap_or(0) as i32;
    *value = options[(now + step).rem_euclid(options.len() as i32) as usize].0;
    true
}

fn chosen<T: PartialEq>(value: T, options: &[(T, &str)]) -> String {
    options.iter().find(|(option, _)| *option == value).map_or("", |(_, name)| name).into()
}

/// Um pedaço do jogo no tamanho em que ele aparece, com o filtro em uso.
fn show_sample(ui: &mut Ui, shared: &mut Shared, area: Rect) {
    if shared.picture.frame().is_none() {
        // Fora do jogo, a amostra é a tela do último jogado ou do primeiro.
        let games = &shared.store.games;
        let recent = games.iter().filter(|(_, record)| record.last_played > 0);
        let recent = recent.max_by_key(|(_, record)| record.last_played).map(|(key, _)| key);
        let first = shared.games.first().map(|game| &game.key);
        let image = recent.into_iter().chain(first).find_map(|key| library::screen(key));
        let Some(image) = image else { return };
        shared.picture.set_frame(image);
    }
    let screen = ui.ctx().content_rect();
    let height = screen.height().min(screen.width() * 0.75);
    let rect = Rect::from_center_size(area.center(), vec2(height * 4.0 / 3.0, height));
    let look = shared.store.config.look();
    let clip = ui.clip_rect();
    ui.set_clip_rect(area);
    shared.picture.paint(ui, rect, look);
    ui.set_clip_rect(clip);
}

fn key_name(key: Key) -> String {
    match key {
        Key::ArrowUp => "Seta para cima".into(),
        Key::ArrowDown => "Seta para baixo".into(),
        Key::ArrowLeft => "Seta para a esquerda".into(),
        Key::ArrowRight => "Seta para a direita".into(),
        Key::Space => "Espaço".into(),
        key => key.name().into(),
    }
}

fn switch(ui: &Ui, right: Pos2, on: bool) {
    let rect = Rect::from_center_size(right - vec2(24.0, 0.0), vec2(48.0, 27.0));
    let fill = if on { theme::ACCENT } else { theme::RAISED };
    ui.painter().rect_filled(rect, CornerRadius::same(14), fill);
    let x = if on { rect.right() - 13.5 } else { rect.left() + 13.5 };
    ui.painter().circle_filled(pos2(x, rect.center().y), 10.0, Color32::WHITE);
}

fn profile_card(ui: &Ui, shared: &Shared, corner: Pos2) {
    let profile = &shared.store.profile;
    let painter = ui.painter();
    let center = corner + vec2(100.0, 104.0);
    let photo = shared.photo.as_ref().map(TextureHandle::id);
    theme::avatar(painter, center, 92.0, photo, &profile.name, profile.color);
    let seconds: f64 = shared.store.games.values().map(|record| record.seconds).sum();
    let count = shared.store.games.values().filter(|record| record.last_played > 0).count();
    let mut y = center.y + 114.0;
    let name = theme::wrapped(painter, &profile.name, theme::strong(24.0), theme::TEXT, 220.0, 1);
    painter.galley(pos2(center.x - name.size().x / 2.0, y), name, theme::TEXT);
    y += 38.0;
    let lines = if count == 0 {
        ["Nenhum jogo jogado ainda".into(), String::new()]
    } else {
        let games = if count == 1 { "1 jogo".into() } else { format!("{count} jogos") };
        [format!("{games} na estrada"), format!("{} de jogo", duration(seconds))]
    };
    for line in lines {
        let point = pos2(center.x, y);
        painter.text(point, Align2::CENTER_TOP, line, theme::body(16.5), theme::MUTED);
        y += 24.0;
    }
}

fn saves() -> std::path::PathBuf {
    store::folder().join("saves")
}

fn show(path: &Path) -> String {
    path.display().to_string()
}

fn open_folder(shared: &mut Shared, folder: &Path) {
    let program = if cfg!(windows) { "explorer" } else { "xdg-open" };
    let opened = std::fs::create_dir_all(folder)
        .and_then(|()| std::process::Command::new(program).arg(folder).spawn());
    if let Err(error) = opened {
        shared.toast(format!("Não consegui abrir {}: {error}", folder.display()));
    }
}
