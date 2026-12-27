//! Escolha do lugar de um estado, com a imagem e a idade de cada um.

use std::time::SystemTime;

use eframe::egui::{
    Align2, Color32, Context, CornerRadius, Id, Rect, Sense, TextureHandle, TextureOptions, Ui,
    Vec2, pos2, vec2,
};

use super::theme;
use crate::input::Nav;
use crate::states::{self, Slot};

const COLUMNS: usize = 4;

pub struct Slots {
    saving: bool,
    selected: usize,
    items: Vec<(Slot, Option<SystemTime>, Option<TextureHandle>)>,
}

pub enum Outcome {
    Waiting,
    Closed,
    Chosen(Slot),
}

/// Há algum estado guardado deste jogo?
pub fn any(game: &str) -> bool {
    Slot::ALL.iter().any(|slot| states::saved_at(game, *slot).is_some())
}

impl Slots {
    pub fn new(ctx: &Context, game: &str, saving: bool) -> Self {
        let items: Vec<_> = Slot::ALL
            .into_iter()
            .map(|slot| {
                let time = states::saved_at(game, slot);
                let image = time.and_then(|_| states::image(game, slot));
                let texture =
                    image.map(|image| ctx.load_texture("estado", image, TextureOptions::LINEAR));
                (slot, time, texture)
            })
            .collect();
        let mut slots = Self { saving, selected: 0, items };
        // Ao guardar, o primeiro lugar vazio; ao restaurar, o mais recente.
        slots.selected = if saving {
            let empty = slots
                .items
                .iter()
                .position(|(slot, time, _)| matches!(slot, Slot::Numbered(_)) && time.is_none());
            empty.unwrap_or(2)
        } else {
            (0..slots.items.len()).max_by_key(|&i| slots.items[i].1).unwrap_or(0)
        };
        slots
    }

    fn allowed(&self, index: usize) -> bool {
        let (slot, time, _) = &self.items[index];
        if self.saving { *slot != Slot::Auto } else { time.is_some() }
    }

    pub fn show(&mut self, ui: &Ui, nav: Nav) -> Outcome {
        if nav.back || nav.menu {
            return Outcome::Closed;
        }
        let count = self.items.len();
        let step = |from: usize, by: isize| {
            let mut index = from as isize + by;
            while (0..count as isize).contains(&index) {
                if self.allowed(index as usize) {
                    return index as usize;
                }
                index += by;
            }
            from
        };
        self.selected = match nav {
            Nav { left: true, .. } => step(self.selected, -1),
            Nav { right: true, .. } => step(self.selected, 1),
            Nav { up: true, .. } => step(self.selected, -(COLUMNS as isize)),
            Nav { down: true, .. } => step(self.selected, COLUMNS as isize),
            _ => self.selected,
        };

        let screen = ui.ctx().content_rect();
        let painter = ui.painter().clone();
        painter.rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(246));
        let width = ((screen.width() - 96.0 - 3.0 * 18.0) / 4.0).min(230.0);
        let card = vec2(width, width * 0.75);
        let cell = vec2(width + 18.0, card.y + 62.0);
        let rows = count.div_ceil(COLUMNS);
        let total = vec2(cell.x * COLUMNS as f32 - 18.0, cell.y * rows as f32 + 70.0);
        let corner = screen.center() - total / 2.0;
        let title = if self.saving { "Guardar estado em" } else { "Restaurar estado" };
        painter.text(corner, Align2::LEFT_TOP, title, theme::title(34.0), theme::TEXT);

        let mut chosen = nav.accept.then_some(self.selected);
        for index in 0..count {
            let allowed = self.allowed(index);
            let place = vec2((index % COLUMNS) as f32 * cell.x, (index / COLUMNS) as f32 * cell.y);
            let rect = Rect::from_min_size(corner + vec2(0.0, 66.0) + place, card);
            let response = ui.interact(rect, Id::unique(("lugar", index)), Sense::CLICK);
            if allowed && response.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                self.selected = index;
            }
            if allowed && response.clicked() {
                chosen = Some(index);
            }
            let (slot, time, texture) = &self.items[index];
            let fade = if allowed { 1.0 } else { 0.4 };
            painter.rect_filled(rect, CornerRadius::same(6), theme::SURFACE.gamma_multiply(fade));
            if let Some(texture) = texture {
                let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                theme::image(&painter, rect, 6, texture.id(), all);
                if !allowed {
                    painter.rect_filled(
                        rect,
                        CornerRadius::same(6),
                        Color32::from_black_alpha(150),
                    );
                }
            } else {
                let color = theme::MUTED.gamma_multiply(fade);
                let font = theme::body(16.0);
                painter.text(rect.center(), Align2::CENTER_CENTER, "Vazio", font, color);
            }
            if index == self.selected && allowed {
                theme::focus_ring(&painter, rect, 6);
            }
            let name = theme::TEXT.gamma_multiply(fade);
            let point = rect.left_bottom() + vec2(1.0, 8.0);
            painter.text(point, Align2::LEFT_TOP, slot.name(), theme::strong(16.0), name);
            if let Some(time) = time {
                let point = point + vec2(0.0, 20.0);
                let color = theme::MUTED.gamma_multiply(fade);
                painter.text(point, Align2::LEFT_TOP, age(*time), theme::body(15.0), color);
            }
        }
        match chosen {
            Some(index) if self.allowed(index) => Outcome::Chosen(self.items[index].0),
            _ => Outcome::Waiting,
        }
    }
}

fn age(time: SystemTime) -> String {
    let minutes = time.elapsed().map_or(0, |elapsed| elapsed.as_secs() / 60);
    match minutes {
        0 => "agora há pouco".into(),
        1..60 => format!("há {minutes} min"),
        60..1440 => format!("há {} h", minutes / 60),
        1440..2880 => "há 1 dia".into(),
        _ => format!("há {} dias", minutes / 1440),
    }
}
