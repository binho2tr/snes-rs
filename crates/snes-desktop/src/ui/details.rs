//! Tela de um jogo: caixa, ficha, história e de onde começar.

use eframe::egui::{
    Align2, Color32, Id, Rect, Sense, TextureHandle, TextureOptions, Ui, pos2, vec2,
};

use super::app::{Launch, MARGIN, Shared};
use super::home::{Shape, button, button_width, duration, glide};
use super::slots::{self, Outcome, Slots};
use super::theme::{self, Icon};
use crate::input::Nav;
use crate::states::Slot;
use crate::store::Language;
use crate::{catalog, library};

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Play,
    Restart,
    States,
    Favorite,
    Language,
}

#[derive(Default)]
pub struct Details {
    selected: usize,
    scroll: f32,
    target: f32,
    /// Jogo cuja caixa grande está carregada.
    loaded: String,
    cover: Option<TextureHandle>,
    has_states: bool,
    slots: Option<Slots>,
}

impl Details {
    /// O jogo pode ter guardado estados: lê tudo de novo na próxima vez.
    pub fn refresh(&mut self) {
        self.loaded.clear();
    }

    pub fn show(&mut self, ui: &mut Ui, shared: &mut Shared, mut nav: Nav) {
        let Some(game) = shared.games.get(shared.current) else {
            shared.screen = shared.previous;
            return;
        };
        let (key, path) = (game.key.clone(), game.path.clone());
        let (title, subtitle, genre) = (game.title.clone(), game.subtitle.clone(), game.genre);
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if self.loaded != key {
            let cover = library::load_image(&catalog::box_path(&key)).ok();
            *self = Self {
                cover: cover.map(|i| ui.ctx().load_texture("caixa", i, TextureOptions::LINEAR)),
                loaded: key.clone(),
                has_states: slots::any(&key),
                ..Self::default()
            };
        }
        shared.hurry(&key);

        // Com os lugares abertos, a tela de baixo não responde.
        let mut slots = self.slots.take();
        let above = nav;
        if slots.is_some() {
            nav = Nav::default();
        }
        if nav.back {
            self.loaded.clear();
            shared.screen = shared.previous;
            return;
        }

        let screen = ui.ctx().content_rect();
        let painter = ui.painter().clone();
        self.backdrop(ui, shared, &key, screen);

        let left = screen.left() + MARGIN;
        let side = (screen.width() * 0.28).clamp(200.0, 380.0);
        let width = screen.width() - side - MARGIN * 3.0;
        let mut y = screen.top() + 26.0;
        let back = Rect::from_min_size(pos2(left - 10.0, y - 6.0), vec2(96.0, 34.0));
        let response = ui.interact(back, Id::unique("voltar"), Sense::CLICK);
        let color = if response.hovered() { theme::TEXT } else { theme::MUTED };
        theme::icon(&painter, pos2(left + 4.0, back.center().y), 18.0, color, &Icon::Back);
        let point = pos2(left + 18.0, back.center().y);
        painter.text(point, Align2::LEFT_CENTER, "Voltar", theme::strong(17.0), color);
        if response.clicked() && slots.is_none() {
            self.loaded.clear();
            shared.screen = shared.previous;
            return;
        }
        y += 52.0;

        let galley = theme::wrapped(&painter, &title, theme::title(48.0), theme::TEXT, width, 2);
        let height = galley.size().y;
        painter.galley(pos2(left - 1.0, y), galley, theme::TEXT);
        y += height + 4.0;
        if !subtitle.is_empty() {
            let font = theme::strong(23.0);
            let galley = theme::wrapped(&painter, &subtitle, font, theme::TEXT, width, 1);
            painter.galley(pos2(left, y), galley, theme::TEXT);
            y += 32.0;
        }
        y += 16.0;

        // Botões
        let resumes = shared.resumes(&key);
        let record = shared.record(&key);
        let mut buttons =
            vec![(Action::Play, if resumes { "Continuar" } else { "Jogar" }, Icon::Play)];
        if resumes {
            buttons.push((Action::Restart, "Do início", Icon::Restart));
        }
        if self.has_states {
            buttons.push((Action::States, "Estados", Icon::Stack));
        }
        let (label, icon) = if record.favorite {
            ("Na minha lista", Icon::Check)
        } else {
            ("Minha lista", Icon::Plus)
        };
        buttons.push((Action::Favorite, label, icon));
        let language = shared.store.config.language;
        let other = if language == Language::Portuguese { "English" } else { "Português" };
        buttons.push((Action::Language, other, Icon::Info));

        if nav.left {
            self.selected = self.selected.saturating_sub(1);
        }
        if nav.right {
            self.selected += 1;
        }
        self.selected = self.selected.min(buttons.len() - 1);
        let mut action = nav.accept.then(|| buttons[self.selected].0);
        if nav.favorite {
            action = Some(Action::Favorite);
        }
        let mut x = left;
        for (index, (kind, label, icon)) in buttons.iter().enumerate() {
            let shape = if index == 0 { Shape::Primary } else { Shape::Secondary };
            if x > left && x + button_width(ui, label) > left + width {
                x = left;
                y += 54.0;
            }
            let (rect, clicked) = button(ui, pos2(x, y), label, icon, shape);
            if index == self.selected && slots.is_none() {
                theme::focus_ring(&painter, rect, 6);
            }
            if clicked && slots.is_none() {
                (self.selected, action) = (index, Some(*kind));
            }
            x = rect.right() + 12.0;
        }
        y += 44.0 + 24.0;

        self.show_text(
            ui,
            shared,
            &key,
            nav,
            Rect::from_min_max(pos2(left, y), pos2(left + width, screen.bottom())),
        );
        let column = Rect::from_min_max(
            pos2(screen.right() - MARGIN - side, screen.top() + 78.0),
            pos2(screen.right() - MARGIN, screen.bottom() - 20.0),
        );
        self.show_card(ui, shared, &key, genre, &file, column);

        if let Some(open) = &mut slots {
            match open.show(ui, above) {
                Outcome::Waiting => self.slots = slots,
                Outcome::Closed => {}
                Outcome::Chosen(slot) => {
                    shared.launch = Some(Launch { path, resume: Some(slot) });
                }
            }
            return;
        }
        match action {
            Some(Action::Play) => {
                shared.launch = Some(Launch { path, resume: resumes.then_some(Slot::Auto) });
            }
            Some(Action::Restart) => shared.launch = Some(Launch { path, resume: None }),
            Some(Action::States) => self.slots = Some(Slots::new(ui.ctx(), &key, false)),
            Some(Action::Favorite) => shared.toggle_favorite(&key),
            Some(Action::Language) => {
                shared.store.config.language = match language {
                    Language::Portuguese => Language::English,
                    Language::English => Language::Portuguese,
                };
                (self.scroll, self.target) = (0.0, 0.0);
                shared.save();
            }
            None => {}
        }
    }

    /// A tela do jogo, bem escura, atrás de tudo.
    fn backdrop(&self, ui: &Ui, shared: &Shared, key: &str, screen: Rect) {
        let Some(texture) = shared.art.get(key).and_then(|art| art.texture.as_ref()) else {
            return;
        };
        let painter = ui.painter();
        let uv = theme::cover_uv(screen, 4.0 / 3.0, 0.3);
        painter.image(texture.id(), screen, uv, Color32::from_gray(56));
        let (solid, clear) = (theme::BACKGROUND, theme::BACKGROUND.gamma_multiply(0.0));
        theme::gradient(painter, screen, [solid.gamma_multiply(0.7), clear, solid, solid]);
    }

    fn show_text(&mut self, ui: &Ui, shared: &Shared, key: &str, nav: Nav, area: Rect) {
        let clip = area.expand2(vec2(4.0, 0.0));
        let painter = ui.painter().with_clip_rect(clip);
        let width = area.width().min(760.0);
        let reading = shared.reading(key);
        let mut blocks = Vec::new();
        if let Some(reading) = &reading {
            if let Some(note) = &reading.note {
                blocks.push((theme::paragraph(&painter, note, 16.0, theme::MUTED, width), 14.0));
            }
            blocks.push((
                theme::paragraph(&painter, &reading.summary, 18.5, theme::TEXT, width),
                24.0,
            ));
            if !reading.story.is_empty() {
                let color = theme::TEXT;
                let font = theme::title(25.0);
                blocks.push((theme::wrapped(&painter, "História", font, color, width, 1), 8.0));
                blocks.push((theme::paragraph(&painter, &reading.story, 18.0, color, width), 24.0));
            }
            blocks.push((
                theme::paragraph(&painter, &reading.source, 14.5, theme::MUTED, width),
                28.0,
            ));
        } else {
            let text = if shared.is_fetching() {
                "Buscando a história deste jogo…"
            } else if shared.store.config.download {
                "Ainda não há um texto sobre este jogo."
            } else {
                "Para ver a história e a caixa, ligue “Baixar da internet” nas configurações, \
                 em Biblioteca."
            };
            blocks.push((theme::paragraph(&painter, text, 18.0, theme::MUTED, width), 0.0));
        }
        let total: f32 = blocks.iter().map(|(galley, gap)| galley.size().y + gap).sum();
        let limit = (total - area.height()).max(0.0);
        if ui.rect_contains_pointer(clip) {
            self.target -= ui.input(|i| i.smooth_scroll_delta().y);
        }
        self.target += 110.0 * (f32::from(u8::from(nav.down)) - f32::from(u8::from(nav.up)));
        self.target = self.target.clamp(0.0, limit);
        glide(ui, &mut self.scroll, self.target);
        let mut y = area.top() - self.scroll;
        for (galley, gap) in blocks {
            let height = galley.size().y;
            painter.galley(pos2(area.left(), y), galley, theme::TEXT);
            y += height + gap;
        }
        // Esmaece onde o texto continua.
        let (solid, clear) = (theme::BACKGROUND, theme::BACKGROUND.gamma_multiply(0.0));
        if self.scroll < limit - 1.0 {
            let edge = Rect::from_min_max(pos2(clip.left(), clip.bottom() - 60.0), clip.max);
            theme::gradient(&painter, edge, [clear, clear, solid, solid]);
        }
        if self.scroll > 1.0 {
            let edge = Rect::from_min_size(clip.min, vec2(clip.width(), 26.0));
            theme::gradient(&painter, edge, [solid, solid, clear, clear]);
        }
    }

    /// Caixa e ficha técnica.
    fn show_card(&self, ui: &Ui, shared: &Shared, key: &str, genre: &str, file: &str, area: Rect) {
        let painter = ui.painter();
        let texture = self.cover.as_ref().or_else(|| shared.art.get(key)?.texture.as_ref());
        let mut y = area.top();
        if let Some(texture) = texture {
            let aspect = if self.cover.is_some() { texture.aspect_ratio() } else { 4.0 / 3.0 };
            let height = (area.width() / aspect).min(area.height() * 0.55);
            let size = vec2(height * aspect, height);
            let rect = Rect::from_min_size(pos2(area.right() - size.x, y), size);
            let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            theme::image(painter, rect, 6, texture.id(), all);
            y += height + 22.0;
        }
        let facts = shared.facts.get(key).cloned().unwrap_or_default();
        let details = shared.art.get(key).map(|art| &art.details);
        let record = shared.record(key);
        let players = match facts.players.as_str() {
            "" => String::new(),
            "1" => "1".into(),
            many => format!("até {many}"),
        };
        let time = if record.seconds >= 60.0 { duration(record.seconds) } else { String::new() };
        let rows = [
            ("Ano", facts.year),
            ("Gênero", genre.to_owned()),
            ("Produção", facts.developer),
            ("Publicação", facts.publisher),
            ("Jogadores", players),
            ("Chip", details.and_then(|d| d.chip.clone()).unwrap_or_default()),
            ("Tempo de jogo", time),
            ("Arquivo", file.to_owned()),
        ];
        let x = area.right() - area.width();
        for (label, value) in rows.into_iter().filter(|(_, value)| !value.is_empty()) {
            if y + 24.0 > area.bottom() {
                break;
            }
            let font = theme::body(15.5);
            painter.text(pos2(x, y), Align2::LEFT_TOP, label, font, theme::MUTED);
            let room = area.width() - 116.0;
            let font = theme::strong(15.5);
            let galley = theme::wrapped(painter, &value, font, theme::TEXT, room, 2);
            let height = galley.size().y;
            painter.galley(pos2(x + 116.0, y), galley, theme::TEXT);
            y += height + 9.0;
        }
    }
}
