//! Tela inicial, com o destaque e as fileiras, e a lista de todos os jogos.

use std::time::{Duration, Instant};

use eframe::egui::{
    Align2, Color32, CornerRadius, Id, Key, Pos2, Rect, RichText, Sense, TextEdit, TextureHandle,
    TextureOptions, Ui, Vec2, pos2, vec2,
};

use super::app::{HEADER_HEIGHT, MARGIN, Screen, Shared};
use super::theme::{self, Icon};
use crate::input::Nav;
use crate::library;
use crate::session::Session;
use crate::store;

/// Tempo parado em um jogo até a demonstração dele começar.
const PREVIEW_DELAY: Duration = Duration::from_millis(900);
/// Tempo com o mouse sobre uma capa até ela ir para o destaque.
const HOVER_DELAY: Duration = Duration::from_millis(180);
const GAP: f32 = 14.0;
const ROW_TITLE: f32 = 38.0;
const LABEL: f32 = 30.0;

struct Row {
    name: String,
    games: Vec<usize>,
    selected: usize,
    /// Seleção que a rolagem já levou em conta.
    shown: usize,
    /// Primeiro cartão à vista e a posição atual da rolagem até ele.
    start: usize,
    scroll: f32,
}

struct Preview {
    key: String,
    session: Session,
    texture: Option<TextureHandle>,
    since: Option<Instant>,
}

#[derive(Default)]
pub struct Home {
    rows: Vec<Row>,
    /// O que determinou as fileiras: refeitas quando muda.
    stamp: u64,
    row: usize,
    scroll: f32,
    scroll_target: f32,
    /// Jogo em destaque e desde quando.
    current: Option<(String, Instant)>,
    hover: Option<(Id, Instant)>,
    preview: Option<Preview>,
    grid_selected: usize,
    grid_scroll: f32,
    grid_target: f32,
    last_search: String,
}

/// Aproxima `value` de `target` no ritmo do relógio, não dos quadros.
pub fn glide(ui: &Ui, value: &mut f32, target: f32) {
    let dt = ui.input(|i| i.stable_dt).min(0.05);
    *value += (target - *value) * (1.0 - (-14.0 * dt).exp());
    if (*value - target).abs() < 0.4 {
        *value = target;
    } else {
        ui.ctx().request_repaint();
    }
}

fn fade(color: Color32, amount: f32) -> Color32 {
    color.gamma_multiply(amount)
}

impl Home {
    pub fn stop_preview(&mut self) {
        self.preview = None;
        self.current = None;
    }

    /// Volta ao começo, onde está o jogo de que se acabou de sair.
    pub fn go_to_top(&mut self) {
        self.rows.clear();
        (self.row, self.scroll, self.scroll_target) = (0, 0.0, 0.0);
    }

    pub fn show(&mut self, ui: &mut Ui, shared: &mut Shared, nav: &mut Nav) {
        if shared.store.config.roms.is_none() || shared.games.is_empty() {
            self.stop_preview();
            shared.show_header(ui, nav);
            welcome(ui, shared, nav);
            return;
        }
        if shared.screen == Screen::All {
            self.stop_preview();
            self.show_all(ui, shared, nav);
        } else {
            self.show_rows(ui, shared, nav);
        }
    }

    // --- Fileiras ---------------------------------------------------------

    fn arrange(&mut self, shared: &Shared) {
        // Mudou a lista de jogos, os favoritos ou o último jogado?
        let mut stamp = shared.games.len() as u64;
        for record in shared.store.games.values() {
            stamp = stamp
                .wrapping_mul(31)
                .wrapping_add(record.last_played * 2 + u64::from(record.favorite));
        }
        // A ordem do mapa não importa: só recalcula à toa se ele mudar.
        if stamp == self.stamp && !self.rows.is_empty() {
            return;
        }
        self.stamp = stamp;
        let selected = self.selected().map(|(name, game)| (name.to_owned(), game));

        let mut rows = Vec::new();
        let mut add = |name: &str, games: Vec<usize>| {
            if !games.is_empty() {
                let (selected, shown, start, scroll) = (0, 0, 0, 0.0);
                rows.push(Row { name: name.into(), games, selected, shown, start, scroll });
            }
        };
        let all = || shared.games.iter().enumerate();
        let mut recent: Vec<_> = all()
            .map(|(i, game)| (shared.record(&game.key).last_played, i))
            .filter(|(time, _)| *time > 0)
            .collect();
        recent.sort_by_key(|&(time, _)| std::cmp::Reverse(time));
        add("Jogados recentemente", recent.into_iter().take(20).map(|(_, i)| i).collect());
        let favorite = |key: &str| shared.store.games.get(key).is_some_and(|r| r.favorite);
        add("Minha lista", all().filter(|(_, g)| favorite(&g.key)).map(|(i, _)| i).collect());
        for genre in library::genres() {
            add(genre, all().filter(|(_, g)| g.genre == genre).map(|(i, _)| i).collect());
        }
        add("Em português", all().filter(|(_, g)| g.portuguese).map(|(i, _)| i).collect());

        // Mantém a rolagem e a seleção das que continuam.
        for row in &mut rows {
            if let Some(old) = self.rows.iter().find(|old| old.name == row.name) {
                (row.start, row.scroll) = (old.start, old.scroll);
                row.selected = old.selected.min(row.games.len() - 1);
            }
        }
        self.rows = rows;
        self.row = self.row.min(self.rows.len() - 1);
        if let Some((name, game)) = selected
            && let Some(row) = self.rows.iter().position(|row| row.name == name)
        {
            self.row = row;
            let row = &mut self.rows[row];
            row.selected = row.games.iter().position(|&g| g == game).unwrap_or(row.selected);
        }
    }

    fn selected(&self) -> Option<(&str, usize)> {
        let row = self.rows.get(self.row)?;
        Some((&row.name, *row.games.get(row.selected)?))
    }

    fn show_rows(&mut self, ui: &mut Ui, shared: &mut Shared, nav: &mut Nav) {
        let row = self.row;
        self.arrange(shared);
        let screen = ui.ctx().content_rect();
        let columns = (screen.width() / 255.0).clamp(3.0, 7.0).floor();
        let width = (screen.width() - MARGIN * 2.0 - GAP * (columns - 0.5)) / (columns + 0.4);
        let card = vec2(width, width * 0.75);
        let row_height = ROW_TITLE + card.y + LABEL + 14.0;
        let hero = Rect::from_min_size(
            screen.min,
            vec2(screen.width(), (screen.height() - row_height - 40.0).max(screen.height() * 0.42)),
        );
        let list = Rect::from_min_max(pos2(screen.left(), hero.bottom()), screen.max);

        if row != self.row {
            // Surgiu ou sumiu uma fileira acima: acompanha a seleção.
            self.scroll_target = self.row as f32 * row_height;
            self.scroll = self.scroll_target;
        }
        if shared.header.is_none() {
            self.navigate_rows(shared, nav, row_height);
        }
        let limit = (self.rows.len() as f32 * row_height + 20.0 - list.height()).max(0.0);
        if ui.rect_contains_pointer(list) {
            let wheel = ui.input(|i| i.smooth_scroll_delta().y);
            self.scroll_target -= wheel;
        }
        self.scroll_target = self.scroll_target.clamp(0.0, limit);
        glide(ui, &mut self.scroll, self.scroll_target);

        self.show_hero(ui, shared, hero);
        shared.show_header(ui, nav);

        let previous_clip = ui.clip_rect();
        ui.set_clip_rect(list);
        for index in 0..self.rows.len() {
            let top = list.top() + index as f32 * row_height - self.scroll;
            if top > list.bottom() || top + row_height < list.top() {
                continue;
            }
            self.show_row(ui, shared, index, top, card, list);
        }
        ui.set_clip_rect(previous_clip);
        let clear = fade(theme::BACKGROUND, 0.0);
        if self.scroll > 1.0 {
            let edge = Rect::from_min_size(list.min, vec2(list.width(), 18.0));
            let solid = theme::BACKGROUND;
            theme::gradient(ui.painter(), edge, [solid, solid, clear, clear]);
        }

        if let Some(text) = progress(shared) {
            let corner = screen.right_bottom() - vec2(MARGIN, 14.0);
            ui.painter().text(corner, Align2::RIGHT_BOTTOM, text, theme::body(15.0), theme::MUTED);
        }
    }

    fn navigate_rows(&mut self, shared: &mut Shared, nav: &Nav, row_height: f32) {
        let mut moved = false;
        if nav.up {
            if self.row == 0 {
                shared.header = Some(0);
                return;
            }
            self.row -= 1;
            moved = true;
        }
        if nav.down && self.row + 1 < self.rows.len() {
            self.row += 1;
            moved = true;
        }
        let row = &mut self.rows[self.row];
        if nav.left && row.selected > 0 {
            row.selected -= 1;
            moved = true;
        }
        if nav.right && row.selected + 1 < row.games.len() {
            row.selected += 1;
            moved = true;
        }
        if moved {
            self.scroll_target = self.row as f32 * row_height;
        }
        let game = row.games[row.selected];
        if nav.accept {
            shared.open_details(game);
        } else if nav.favorite {
            let key = shared.games[game].key.clone();
            shared.toggle_favorite(&key);
        }
    }

    fn show_row(
        &mut self,
        ui: &mut Ui,
        shared: &mut Shared,
        index: usize,
        top: f32,
        card: Vec2,
        list: Rect,
    ) {
        let active = index == self.row && shared.header.is_none();
        let color = if index == self.row { theme::TEXT } else { theme::MUTED };
        let left = list.left() + MARGIN;
        let font = theme::strong(19.0);
        let name = &self.rows[index].name;
        ui.painter().text(pos2(left, top + 17.0), Align2::LEFT_CENTER, name, font, color);

        let step = card.x + GAP;
        let row = &mut self.rows[index];
        let fits = ((list.width() - MARGIN * 2.0 + GAP) / step).floor().max(1.0) as usize;
        let last_start = row.games.len().saturating_sub(fits);
        let corner = pos2(list.left(), top + ROW_TITLE);
        let band = Rect::from_min_size(corner, vec2(list.width(), card.y));
        if row.shown != row.selected {
            // Rola só o bastante para a seleção aparecer inteira.
            row.shown = row.selected;
            row.start = row.start.min(row.selected).max((row.selected + 1).saturating_sub(fits));
        }
        let mut arrows = Vec::new();
        if ui.rect_contains_pointer(band.intersect(list)) {
            let sideways = ui.input(|i| i.smooth_scroll_delta().x);
            if sideways < -6.0 {
                row.start += 1;
            } else if sideways > 6.0 {
                row.start = row.start.saturating_sub(1);
            }
            for (back, visible) in [(true, row.start > 0), (false, row.start < last_start)] {
                if !visible {
                    continue;
                }
                let x = if back { band.left() } else { band.right() - MARGIN + 6.0 };
                let rect = Rect::from_min_size(pos2(x, band.top()), vec2(MARGIN - 6.0, card.y));
                let response = ui.interact(rect, Id::unique(("seta", index, back)), Sense::CLICK);
                if response.clicked() {
                    row.start =
                        if back { row.start.saturating_sub(fits) } else { row.start + fits };
                }
                arrows.push((rect, back, response.hovered()));
            }
        }
        row.start = row.start.min(last_start);
        let target = row.start as f32 * step;
        glide(ui, &mut row.scroll, target);
        let (scroll, selected) = (row.scroll, row.selected);

        let games = row.games.clone();
        let mut focused = None;
        for (i, game) in games.into_iter().enumerate() {
            let corner = pos2(left + i as f32 * step - scroll, band.top());
            let rect = Rect::from_min_size(corner, card);
            if rect.right() < list.left() || rect.left() > list.right() {
                continue;
            }
            if active && i == selected {
                focused = Some((i, game, rect));
            } else {
                self.show_card(ui, shared, index, i, game, rect, false);
            }
        }
        // Por último, para o contorno ficar por cima das vizinhas.
        if let Some((i, game, rect)) = focused {
            self.show_card(ui, shared, index, i, game, rect, true);
        }
        for (rect, back, hovered) in arrows {
            let shade = Color32::from_black_alpha(if hovered { 215 } else { 150 });
            ui.painter().rect_filled(rect, CornerRadius::same(4), shade);
            let icon = if back { Icon::Back } else { Icon::Forward };
            theme::icon(ui.painter(), rect.center(), 26.0, theme::TEXT, &icon);
        }
    }

    #[expect(clippy::too_many_arguments)]
    fn show_card(
        &mut self,
        ui: &Ui,
        shared: &mut Shared,
        row: usize,
        column: usize,
        game: usize,
        rect: Rect,
        focused: bool,
    ) {
        let id = Id::unique(("capa", row, column));
        let response = card(ui, shared, id, game, rect, focused);
        if response.clicked() {
            shared.open_details(game);
        }
        // O mouse precisa parar na capa: ao atravessar a tela, nada muda.
        let moving = ui.input(|i| i.pointer.delta() != Vec2::ZERO);
        if response.hovered() && (moving || self.hover.is_some_and(|(hover, _)| hover == id)) {
            let since = match self.hover {
                Some((hover, since)) if hover == id => since,
                _ => Instant::now(),
            };
            self.hover = Some((id, since));
            if since.elapsed() >= HOVER_DELAY {
                self.hover = None;
                self.row = row;
                self.rows[row].selected = column;
                self.rows[row].shown = column; // Já está à vista: não rola
                shared.header = None;
            } else {
                ui.ctx().request_repaint_after(HOVER_DELAY - since.elapsed());
            }
        }
    }

    // --- Destaque ---------------------------------------------------------

    fn show_hero(&mut self, ui: &mut Ui, shared: &mut Shared, hero: Rect) {
        let Some((_, index)) = self.selected() else { return };
        let game = &shared.games[index];
        let (key, path) = (game.key.clone(), game.path.clone());
        if self.current.as_ref().is_none_or(|(current, _)| *current != key) {
            self.current = Some((key.clone(), Instant::now()));
            self.preview = None;
        }
        self.update_preview(ui, shared, &key, &path);

        // A imagem ocupa a direita e se dissolve no fundo.
        let picture = Rect::from_min_max(
            pos2(hero.left() + hero.width() * 0.36, hero.top()),
            hero.right_bottom(),
        );
        let painter = ui.painter().with_clip_rect(hero);
        let uv = |rect| theme::cover_uv(rect, 4.0 / 3.0, 0.35);
        let live = self.preview.as_ref().and_then(|p| Some((p.texture.as_ref()?, p.since?)));
        let appear = live.map_or(0.0, |(_, since)| (since.elapsed().as_secs_f32() / 0.5).min(1.0));
        if let Some(texture) = shared.art.get(&key).and_then(|art| art.texture.as_ref())
            && appear < 1.0
        {
            let aspect = if live.is_some() { 4.0 / 3.0 } else { texture_aspect(texture) };
            let uv = theme::cover_uv(picture, aspect, 0.35);
            painter.image(texture.id(), picture, uv, Color32::WHITE);
        }
        if let Some((texture, _)) = live {
            painter.image(
                texture.id(),
                picture,
                uv(picture),
                Color32::WHITE.gamma_multiply(appear),
            );
        }
        let solid = theme::BACKGROUND;
        let clear = fade(solid, 0.0);
        let side = Rect::from_min_size(picture.min, vec2(picture.width() * 0.55, hero.height()));
        theme::gradient(&painter, side, [solid, clear, solid, clear]);
        let below = Rect::from_min_max(pos2(hero.left(), hero.bottom() - 130.0), hero.max);
        theme::gradient(&painter, below, [clear, clear, solid, solid]);
        let above = Rect::from_min_size(hero.min, vec2(hero.width(), HEADER_HEIGHT * 1.6));
        let shade = fade(solid, 0.85);
        theme::gradient(&painter, above, [shade, shade, clear, clear]);

        self.hero_text(ui, shared, hero, index);
    }

    fn hero_text(&self, ui: &mut Ui, shared: &mut Shared, hero: Rect, index: usize) {
        let game = &shared.games[index];
        let key = game.key.clone();
        let record = shared.record(&key);
        let painter = ui.painter().clone();
        let left = hero.left() + MARGIN;
        let width = (hero.width() * 0.46).min(640.0);
        let scale = (hero.height() / 400.0).clamp(0.72, 1.25);

        let mut facts = vec![game.genre.to_owned()];
        if let Some(known) = shared.facts.get(&key) {
            facts.extend([&known.year, &known.developer].map(Clone::clone));
        }
        let details = shared.art.get(&key).map(|art| &art.details);
        facts.extend(details.and_then(|d| d.chip.as_ref()).map(|chip| format!("Chip {chip}")));
        if game.portuguese {
            facts.push("Em português".into());
        }
        if record.last_played > 0 {
            facts.push(played(&record));
        }
        facts.retain(|fact| !fact.is_empty());

        let title = theme::wrapped(
            &painter,
            &game.title,
            theme::title(50.0 * scale),
            theme::TEXT,
            width,
            if hero.height() < 330.0 { 1 } else { 2 },
        );
        let subtitle = (!game.subtitle.is_empty()).then(|| {
            let font = theme::strong(22.0 * scale);
            theme::wrapped(&painter, &game.subtitle, font, theme::TEXT, width, 1)
        });
        let font = theme::strong(16.0);
        let facts = theme::wrapped(&painter, &facts.join("  ·  "), font, theme::MUTED, width, 1);

        let buttons = hero.bottom() - 34.0 - 44.0;
        // O resumo só entra se sobrar altura para ele.
        let used = title.size().y
            + subtitle.as_ref().map_or(0.0, |subtitle| subtitle.size().y + 6.0)
            + facts.size().y
            + 40.0;
        let room = buttons - (hero.top() + HEADER_HEIGHT) - used;
        let lines = ((room / 24.0) as usize).min(4);
        let summary = shared.reading(&key).filter(|_| lines > 1).map(|reading| {
            let text = reading.summary.split('\n').next().unwrap_or_default().to_owned();
            theme::wrapped(&painter, &text, theme::body(17.5), theme::TEXT, width, lines)
        });

        // De baixo para cima, para os botões não mudarem de lugar.
        let mut y = buttons - 20.0;
        if let Some(summary) = summary {
            y -= summary.size().y;
            painter.galley(pos2(left, y), summary, theme::TEXT);
            y -= 12.0;
        }
        y -= facts.size().y;
        painter.galley(pos2(left, y), facts, theme::MUTED);
        if let Some(subtitle) = subtitle {
            y -= subtitle.size().y + 6.0;
            painter.galley(pos2(left, y), subtitle, theme::TEXT);
        }
        y -= title.size().y + 4.0;
        painter.galley(pos2(left, y), title, theme::TEXT);

        let play = if shared.resumes(&key) { "Continuar" } else { "Jogar" };
        let play = button(ui, pos2(left, buttons), play, &Icon::Play, Shape::Primary);
        let corner = pos2(play.0.right() + 12.0, buttons);
        let more = button(ui, corner, "Mais informações", &Icon::Info, Shape::Secondary);
        let (icon, label) = if record.favorite {
            (Icon::Check, "Na minha lista")
        } else {
            (Icon::Plus, "Minha lista")
        };
        let corner = pos2(more.0.right() + 12.0, buttons);
        let list = button(ui, corner, label, &icon, Shape::Secondary);
        if play.1 {
            shared.play(index);
        } else if more.1 {
            shared.open_details(index);
        } else if list.1 {
            shared.toggle_favorite(&key);
        }
    }

    fn update_preview(&mut self, ui: &Ui, shared: &Shared, key: &str, path: &std::path::Path) {
        let (enabled, focused) = (shared.store.config.preview, ui.input(|i| i.focused));
        if !enabled || !focused {
            self.preview = None;
            return;
        }
        if let Some(preview) = &mut self.preview {
            if let Some(frame) = preview.session.take_frame() {
                let options = TextureOptions::LINEAR;
                match &mut preview.texture {
                    Some(texture) => texture.set(frame, options),
                    None => {
                        preview.texture = Some(ui.ctx().load_texture(&preview.key, frame, options));
                        preview.since = Some(Instant::now());
                    }
                }
            }
            return;
        }
        let Some((_, since)) = &self.current else { return };
        let Some(art) = shared.art.get(key).filter(|art| art.texture.is_some()) else { return };
        if since.elapsed() < PREVIEW_DELAY {
            ui.ctx().request_repaint_after(PREVIEW_DELAY - since.elapsed());
            return;
        }
        let session = Session::preview(path, art.details.frame.max(1), ui.ctx());
        self.preview = Some(Preview { key: key.into(), session, texture: None, since: None });
    }

    // --- Todos os jogos ---------------------------------------------------

    fn show_all(&mut self, ui: &mut Ui, shared: &mut Shared, nav: &mut Nav) {
        let screen = ui.ctx().content_rect();
        let words = shared.search.to_lowercase();
        let found: Vec<usize> = (0..shared.games.len())
            .filter(|&i| words.split_whitespace().all(|w| shared.games[i].search.contains(w)))
            .collect();
        if self.last_search != shared.search {
            self.last_search.clone_from(&shared.search);
            (self.grid_selected, self.grid_target, self.grid_scroll) = (0, 0.0, 0.0);
        }

        let columns = (screen.width() / 215.0).clamp(3.0, 10.0) as usize;
        let width = (screen.width() - MARGIN * 2.0 - GAP * (columns - 1) as f32) / columns as f32;
        let card_size = vec2(width, width * 0.75);
        let step = card_size.y + LABEL + 16.0;
        let list = Rect::from_min_max(
            pos2(screen.left(), screen.top() + HEADER_HEIGHT + 54.0),
            screen.max,
        );

        if shared.header.is_none() {
            let before = self.grid_selected;
            if nav.back {
                shared.screen = Screen::Home;
                shared.search.clear();
                return;
            }
            if nav.up {
                if before < columns {
                    shared.header = Some(1);
                } else {
                    self.grid_selected -= columns;
                }
            }
            if nav.down {
                self.grid_selected += columns;
            }
            if nav.left {
                self.grid_selected = before.saturating_sub(1);
            }
            if nav.right {
                self.grid_selected += 1;
            }
            self.grid_selected = self.grid_selected.min(found.len().saturating_sub(1));
            if before != self.grid_selected {
                let top = (self.grid_selected / columns) as f32 * step;
                let highest = top + step - list.height() + 10.0;
                self.grid_target = self.grid_target.min(top).max(highest);
            }
            if let Some(&game) = found.get(self.grid_selected) {
                if nav.accept {
                    shared.open_details(game);
                } else if nav.favorite {
                    let key = shared.games[game].key.clone();
                    shared.toggle_favorite(&key);
                }
            }
        }
        self.grid_target -= ui.input(|i| i.smooth_scroll_delta().y);
        let limit = found.len().div_ceil(columns) as f32 * step + 20.0 - list.height();
        self.grid_target = self.grid_target.clamp(0.0, limit.max(0.0));
        glide(ui, &mut self.grid_scroll, self.grid_target);
        let scroll = self.grid_scroll;

        shared.show_header(ui, nav);
        self.search_field(ui, shared, found.len());

        let previous_clip = ui.clip_rect();
        ui.set_clip_rect(list);
        let mut focused = None;
        for (i, &game) in found.iter().enumerate() {
            let x = screen.left() + MARGIN + (i % columns) as f32 * (width + GAP);
            let y = list.top() + 12.0 + (i / columns) as f32 * step - scroll;
            let rect = Rect::from_min_size(pos2(x, y), card_size);
            if rect.bottom() + LABEL < list.top() || rect.top() > list.bottom() {
                continue;
            }
            if i == self.grid_selected && shared.header.is_none() {
                focused = Some((i, game, rect));
                continue;
            }
            self.grid_card(ui, shared, i, game, rect, false);
        }
        if let Some((i, game, rect)) = focused {
            self.grid_card(ui, shared, i, game, rect, true);
        }
        ui.set_clip_rect(previous_clip);
        if found.is_empty() {
            let text = format!("Nenhum jogo com “{}”.", shared.search.trim());
            let center = pos2(screen.center().x, list.top() + 90.0);
            let font = theme::body(20.0);
            ui.painter().text(center, Align2::CENTER_CENTER, text, font, theme::MUTED);
        }
    }

    fn grid_card(
        &mut self,
        ui: &Ui,
        shared: &mut Shared,
        i: usize,
        game: usize,
        rect: Rect,
        focused: bool,
    ) {
        let response = card(ui, shared, Id::unique(("todos", i)), game, rect, focused);
        if response.clicked() {
            shared.open_details(game);
        }
        if response.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
            self.grid_selected = i;
            shared.header = None;
        }
    }

    fn search_field(&mut self, ui: &mut Ui, shared: &mut Shared, found: usize) {
        let screen = ui.ctx().content_rect();
        let rect = Rect::from_min_size(
            pos2(screen.left() + MARGIN, screen.top() + HEADER_HEIGHT + 4.0),
            vec2(380.0_f32.min(screen.width() - MARGIN * 2.0), 42.0),
        );
        ui.painter().rect_filled(rect, CornerRadius::same(6), theme::SURFACE);
        let center = pos2(rect.left() + 23.0, rect.center().y);
        theme::icon(ui.painter(), center, 18.0, theme::MUTED, &Icon::Search);
        let inner = Rect::from_min_max(rect.min + vec2(44.0, 9.0), rect.max - vec2(12.0, 7.0));
        let edit = TextEdit::singleline(&mut shared.search)
            .frame(eframe::egui::Frame::NONE)
            .font(theme::body(18.0))
            .text_color(theme::TEXT)
            .hint_text(RichText::new("Buscar jogos").font(theme::body(18.0)));
        let response = ui.put(inner, edit);
        // Digitar em qualquer ponto da tela já busca.
        let typed = ui.input(|i| {
            i.events.iter().any(
                |event| matches!(event, eframe::egui::Event::Text(text) if !text.trim().is_empty()),
            )
        });
        let shortcut = ui.input(|i| i.key_pressed(Key::F));
        if std::mem::take(&mut shared.search_focus) {
            response.request_focus();
        } else if typed && !shortcut && !response.has_focus() {
            ui.input(|i| {
                for event in &i.events {
                    if let eframe::egui::Event::Text(text) = event {
                        shared.search.push_str(text);
                    }
                }
            });
            response.request_focus();
        }
        if response.has_focus() && ui.input(|i| i.key_pressed(Key::ArrowDown)) {
            response.surrender_focus();
        }
        let count = if found == 1 { "1 jogo".into() } else { format!("{found} jogos") };
        let point = pos2(rect.right() + 18.0, rect.center().y);
        let font = theme::body(16.0);
        ui.painter().text(point, Align2::LEFT_CENTER, count, font, theme::MUTED);
    }
}

/// O que está sendo feito em segundo plano.
fn progress(shared: &Shared) -> Option<String> {
    let covers = shared.covers.as_ref().map_or(0, |covers| covers.remaining());
    if covers > 0 {
        return Some(format!("Preparando as telas: faltam {covers}"));
    }
    if !shared.store.config.download {
        return None;
    }
    let (boxes, texts) = shared.catalog.as_ref()?.remaining();
    match (boxes, texts) {
        (0, 0) => None,
        (0, texts) => Some(format!("Baixando as histórias: faltam {texts}")),
        (boxes, _) => Some(format!("Baixando as caixas: faltam {boxes}")),
    }
}

fn texture_aspect(texture: &TextureHandle) -> f32 {
    // As telas do SNES têm pontos mais largos que altos: valem 4:3.
    let [width, height] = texture.resolution();
    if width == 256 && matches!(height, 224 | 239) { 4.0 / 3.0 } else { texture.aspect_ratio() }
}

/// Capa com o nome embaixo.
fn card(
    ui: &Ui,
    shared: &Shared,
    id: Id,
    game: usize,
    rect: Rect,
    focused: bool,
) -> eframe::egui::Response {
    let game = &shared.games[game];
    let visible = rect.intersect(ui.clip_rect());
    let response = ui.interact(visible, id, Sense::CLICK);
    let grow = ui.ctx().animate_bool_with_time(id.with("foco"), focused, 0.12);
    let rect = rect.expand(rect.width() * 0.022 * grow);
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(5), theme::SURFACE);
    if let Some(texture) = shared.cover(&game.key) {
        let aspect = texture_aspect(texture);
        if aspect < 1.1 {
            // Caixa em pé, como as japonesas: inteira, sobre ela mesma escurecida.
            let uv = theme::cover_uv(rect, aspect, 0.5);
            theme::image(painter, rect, 5, texture.id(), uv);
            painter.rect_filled(rect, CornerRadius::same(5), Color32::from_black_alpha(190));
            let size = vec2(rect.height() * aspect, rect.height());
            let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(
                texture.id(),
                Rect::from_center_size(rect.center(), size),
                all,
                Color32::WHITE,
            );
        } else {
            let uv = theme::cover_uv(rect, aspect, 0.5);
            theme::image(painter, rect, 5, texture.id(), uv);
        }
    } else {
        if !shared.art.contains_key(&game.key)
            && let Some(covers) = &shared.covers
        {
            covers.hurry(&game.key);
        }
        let font = theme::title(rect.width() * 0.105);
        let width = rect.width() - 28.0;
        let galley = theme::wrapped(painter, &game.title, font, theme::MUTED, width, 3);
        let corner = rect.center() - galley.size() / 2.0;
        painter.galley(corner, galley, theme::MUTED);
    }
    if response.hovered() && !focused {
        painter.rect_filled(rect, CornerRadius::same(5), Color32::from_white_alpha(14));
    }
    if grow > 0.0 {
        theme::focus_ring(painter, rect, 5);
    }
    let color = if focused { theme::TEXT } else { theme::MUTED };
    let label = theme::wrapped(painter, &game.label, theme::body(16.0), color, rect.width(), 1);
    painter.galley(pos2(rect.left(), rect.bottom() + 7.0), label, color);
    response
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Primary,
    Secondary,
}

/// Botão com ícone. Devolve a área e se foi clicado.
pub fn button(ui: &Ui, corner: Pos2, label: &str, icon: &Icon, shape: Shape) -> (Rect, bool) {
    let painter = ui.painter();
    let rect = Rect::from_min_size(corner, vec2(button_width(ui, label), 44.0));
    let galley = painter.layout_no_wrap(label.into(), theme::strong(18.0), Color32::PLACEHOLDER);
    let response = ui.interact(rect, Id::unique(("botão", label)), Sense::CLICK);
    let (fill, color) = match shape {
        Shape::Primary => (theme::TEXT, theme::BACKGROUND),
        Shape::Secondary => (theme::RAISED, theme::TEXT),
    };
    let fill = if response.hovered() { fill.gamma_multiply(0.85) } else { fill };
    painter.rect_filled(rect, CornerRadius::same(5), fill);
    theme::icon(painter, pos2(rect.left() + 26.0, rect.center().y), 19.0, color, icon);
    let text = pos2(rect.left() + 45.0, rect.center().y - galley.size().y / 2.0);
    painter.galley(text, galley, color);
    (rect, response.clicked())
}

pub fn button_width(ui: &Ui, label: &str) -> f32 {
    let font = theme::strong(18.0);
    ui.painter().layout_no_wrap(label.into(), font, Color32::PLACEHOLDER).size().x + 68.0
}

pub fn duration(seconds: f64) -> String {
    let minutes = (seconds / 60.0) as u64;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "menos de 1 min".into(),
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

fn played(record: &store::Record) -> String {
    let days = store::now().saturating_sub(record.last_played) / 86400;
    let when = match days {
        0 => "nas últimas 24 h".into(),
        1 => "há 1 dia".into(),
        days => format!("há {days} dias"),
    };
    format!("{} de jogo, {when}", duration(record.seconds))
}

/// Primeira vez, ou pasta sem ROMs.
fn welcome(ui: &Ui, shared: &mut Shared, nav: &Nav) {
    let screen = ui.ctx().content_rect();
    let painter = ui.painter();
    let (title, text) = if shared.store.config.roms.is_none() {
        (
            "Onde estão os seus jogos?",
            "Escolha a pasta das ROMs. As subpastas também entram, e os arquivos podem estar em .zip.",
        )
    } else {
        (
            "Não achei jogos nessa pasta",
            "Procuro arquivos .sfc, .smc, .swc, .fig e .zip. Escolha outra pasta.",
        )
    };
    let left = screen.left() + MARGIN;
    let width = (screen.width() - MARGIN * 2.0).min(640.0);
    let mut y = screen.center().y - 110.0;
    let title = theme::wrapped(painter, title, theme::title(54.0), theme::TEXT, width, 2);
    let height = title.size().y;
    painter.galley(pos2(left, y), title, theme::TEXT);
    y += height + 12.0;
    let text = theme::wrapped(painter, text, theme::body(19.0), theme::MUTED, width, 4);
    let height = text.size().y;
    painter.galley(pos2(left, y), text, theme::MUTED);
    y += height + 26.0;
    let (_, clicked) = button(ui, pos2(left, y), "Escolher pasta", &Icon::Plus, Shape::Primary);
    if clicked || (nav.accept && shared.header.is_none()) {
        shared.choose_folder(ui.ctx());
    } else if nav.up {
        shared.header = Some(0);
    }
}
