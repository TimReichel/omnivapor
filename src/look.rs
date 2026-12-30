//! How the window looks: colors, font and the few widgets that egui does not have in this form.
//! Near-black and neutral, so that the pictures of the themes provide the color. White marks what is chosen or comes next.
use eframe::egui::{self, vec2, Align, Align2, Button, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Layout, Margin, Rect, Response, RichText, Role, Sense, Stroke, StrokeKind, TextStyle, Ui, Vec2, WidgetInfo};
use std::sync::Arc;

pub const BACK: Color32 = Color32::from_rgb(18, 18, 20);
pub const SIDE: Color32 = Color32::from_rgb(11, 11, 12);
pub const CARD: Color32 = Color32::from_rgb(27, 27, 30);
const RAISED: Color32 = Color32::from_rgb(44, 44, 49);
const HOVER: Color32 = Color32::from_rgb(58, 58, 64);
const LINE: Color32 = Color32::from_rgb(40, 40, 44);
pub const TEXT: Color32 = Color32::from_rgb(236, 236, 238);
pub const DIM: Color32 = Color32::from_rgb(160, 160, 168);
pub const WHITE: Color32 = Color32::WHITE;
pub const GREEN: Color32 = Color32::from_rgb(70, 190, 110);
pub const YELLOW: Color32 = Color32::from_rgb(226, 172, 66);
pub const RED: Color32 = Color32::from_rgb(240, 110, 100);

pub const GAP: f32 = 14.0;
const ROUND: CornerRadius = CornerRadius::same(10);

fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn setup(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let files: [(&str, &[u8], FontFamily); 2] = [
        ("regular", include_bytes!("../data/fonts/Archivo-Regular.ttf"), FontFamily::Proportional),
        ("semibold", include_bytes!("../data/fonts/Archivo-SemiBold.ttf"), bold()),
    ];
    // The fonts that come with egui stay behind it for everything that Archivo does not have.
    let rest = fonts.families[&FontFamily::Proportional].clone();
    for (name, data, family) in files {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
        fonts.families.insert(family, std::iter::once(name.to_string()).chain(rest.clone()).collect());
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
    ctx.all_styles_mut(|s| {
        s.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
        s.text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
        s.text_styles.insert(TextStyle::Small, FontId::proportional(12.5));
        s.text_styles.insert(TextStyle::Heading, FontId::new(24.0, bold()));
        s.interaction.selectable_labels = false;
        let p = &mut s.spacing;
        p.item_spacing = vec2(8.0, 6.0);
        p.button_padding = vec2(12.0, 6.0);
        p.interact_size.y = 30.0;
        p.slider_width = 150.0;
        p.menu_margin = Margin::same(6);
        p.scroll = egui::style::ScrollStyle::floating();
        let v = &mut s.visuals;
        v.panel_fill = BACK;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(8);
        v.extreme_bg_color = SIDE;
        v.text_edit_bg_color = Some(RAISED);
        v.weak_text_color = Some(DIM);
        v.selection.bg_fill = Color32::from_rgb(78, 78, 86);
        v.selection.stroke = Stroke::new(1.0, WHITE);
        v.slider_trailing_fill = true;
        v.handle_shape = egui::style::HandleShape::Circle;
        let w = &mut v.widgets;
        w.noninteractive.fg_stroke.color = TEXT;
        w.noninteractive.bg_stroke.color = LINE;
        for (s, fill, text) in [(&mut w.inactive, RAISED, TEXT), (&mut w.hovered, HOVER, WHITE), (&mut w.active, HOVER, WHITE), (&mut w.open, HOVER, WHITE)] {
            (s.bg_fill, s.weak_bg_fill) = (fill, fill);
            s.fg_stroke.color = text;
            s.bg_stroke = Stroke::NONE;
            s.expansion = 0.0;
            s.corner_radius = CornerRadius::same(7);
        }
    });
}

/// Semibold text.
pub fn strong(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, bold())).color(TEXT)
}

pub fn small(text: impl Into<String>) -> RichText {
    RichText::new(text).small().color(DIM)
}

/// The one button that is the next step.
pub fn primary(text: impl Into<String>) -> Button<'static> {
    Button::new(strong(text, 14.0).color(SIDE)).fill(WHITE)
}

pub fn danger(text: impl Into<String>) -> Button<'static> {
    Button::new(strong(text, 14.0).color(SIDE)).fill(RED)
}

fn focus_ring(ui: &Ui, r: &Response, rect: Rect, round: CornerRadius) {
    if r.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), round, Stroke::new(2.0, DIM), StrokeKind::Outside);
    }
}

/// On and off. `label` is for screen readers, the visible text stands next to it.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    // As tall as a button, so that both stand on one line.
    let (space, mut r) = ui.allocate_exact_size(vec2(40.0, 30.0), Sense::click());
    let rect = Rect::from_center_size(space.center(), vec2(40.0, 22.0));
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    let (state, enabled) = (*on, ui.is_enabled());
    r.widget_info(|| WidgetInfo::selected(Role::Switch, enabled, state, label));
    let t = ui.ctx().animate_bool(r.id, state);
    let off = if r.hovered() { HOVER } else { RAISED };
    let half = rect.height() / 2.0;
    let round = CornerRadius::same(11);
    ui.painter().rect_filled(rect, round, off.lerp_to_gamma(WHITE, t));
    let x = egui::lerp(rect.left() + half..=rect.right() - half, t);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), half - 4.0, DIM.lerp_to_gamma(SIDE, t));
    focus_ring(ui, &r, rect, CornerRadius::same(13));
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Entry in the sidebar, with a number at its end if there is something to do.
pub fn nav(ui: &mut Ui, chosen: bool, text: &str, count: usize) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Tab, true, chosen, if count > 0 { format!("{text} ({count})") } else { text.into() }));
    let round = CornerRadius::same(8);
    let p = ui.painter();
    if chosen || r.hovered() {
        p.rect_filled(rect, round, if chosen { RAISED } else { CARD });
    }
    let font = if chosen { FontId::new(14.5, bold()) } else { FontId::proportional(14.5) };
    p.text(rect.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, text, font, if chosen || r.hovered() { WHITE } else { DIM });
    if count > 0 {
        let center = rect.right_center() - vec2(20.0, 0.0);
        p.circle_filled(center, 10.0, WHITE);
        p.text(center, Align2::CENTER_CENTER, count, FontId::new(12.0, bold()), SIDE);
    }
    focus_ring(ui, &r, rect.shrink(2.0), round);
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Title of a page, with controls at the right end.
pub fn title(ui: &mut Ui, text: &str, controls: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.heading(text);
        ui.with_layout(Layout::right_to_left(Align::Center), controls);
    });
    ui.add_space(10.0);
}

pub fn section(ui: &mut Ui, text: &str) {
    ui.add_space(14.0);
    ui.label(strong(text, 15.5));
    ui.add_space(2.0);
}

/// Surface that holds rows.
pub fn group(ui: &mut Ui, rows: impl FnOnce(&mut Ui)) {
    Frame::new().fill(CARD).corner_radius(ROUND).inner_margin(Margin::symmetric(16, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        rows(ui);
    });
}

/// Row in a group: text on the left, controls on the right. All but the first have a line above them.
pub fn row(ui: &mut Ui, first: bool, text: impl FnOnce(&mut Ui), controls: impl FnOnce(&mut Ui)) {
    if !first {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, 0.0, LINE);
    }
    ui.add_space(10.0);
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        controls(ui);
        ui.add_space(12.0);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.spacing_mut().interact_size.y = 0.0;
            // Puts one line of text level with the controls.
            ui.add_space(7.0);
            text(ui);
        });
    });
    ui.add_space(10.0);
}

/// Name and an explanation below it.
pub fn describe(ui: &mut Ui, name: &str, extra: &str, text: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(strong(name, 14.0));
        if !extra.is_empty() {
            ui.label(small(extra));
        }
    });
    if !text.is_empty() {
        ui.add(egui::Label::new(small(text)).wrap());
    }
}

/// Message at the top of the page. The color of the dot says how urgent it is.
pub fn banner(ui: &mut Ui, color: Color32, text: &str, controls: impl FnOnce(&mut Ui)) {
    Frame::new().fill(CARD).corner_radius(ROUND).inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            controls(ui);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 0.0), Layout::left_to_right(Align::Min), |ui| {
                ui.set_width(ui.available_width());
                let (dot, _) = ui.allocate_exact_size(vec2(10.0, 28.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.0, color);
                ui.vertical(|ui| {
                    ui.add_space(5.0);
                    ui.add(egui::Label::new(text).wrap());
                });
            });
        });
    });
    ui.add_space(6.0);
}

/// Surface of a dialog.
pub fn dialog(ui: &Ui) -> Frame {
    Frame::popup(ui.style()).corner_radius(CornerRadius::same(12)).inner_margin(16)
}

/// Lays out cards of the same size next to each other, as many as fit.
pub fn grid<T>(ui: &mut Ui, items: &[T], min: f32, height: impl Fn(f32) -> f32, mut card: impl FnMut(&mut Ui, Rect, &T)) {
    let room = ui.available_width();
    let columns = (((room + GAP) / (min + GAP)).floor() as usize).max(1);
    let width = ((room + GAP) / columns as f32 - GAP).floor();
    let size = Vec2::new(width, height(width));
    ui.spacing_mut().item_spacing = Vec2::splat(GAP);
    for line in items.chunks(columns) {
        ui.horizontal_top(|ui| {
            for i in line {
                let (_, rect) = ui.allocate_space(size);
                if ui.is_rect_visible(rect) {
                    card(ui, rect, i);
                }
            }
        });
    }
}

/// Height of a picture on a card of this width. The pictures are 16 to 10.
pub fn picture_height(width: f32) -> f32 {
    (width / 1.6).round()
}

/// Upper part of a card. Without a picture it shows the first letter of the name.
pub fn cover(ui: &Ui, card: Rect, picture: Option<&egui::TextureHandle>, name: &str) -> Rect {
    let rect = Rect::from_min_size(card.min, vec2(card.width(), picture_height(card.width())));
    let round = CornerRadius { nw: 10, ne: 10, sw: 0, se: 0 };
    match picture {
        Some(p) => egui::Image::new(p).corner_radius(round).paint_at(ui, rect),
        None => {
            ui.painter().rect_filled(rect, round, RAISED);
            let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, letter, FontId::new(56.0, bold()), HOVER.lerp_to_gamma(DIM, 0.3));
        }
    }
    rect
}

pub fn card(ui: &Ui, rect: Rect, hovered: bool) {
    ui.painter().rect_filled(rect, ROUND, if hovered { RAISED } else { CARD });
}

/// Frame around the chosen card, and a weaker one for the keyboard.
pub fn card_frame(ui: &Ui, rect: Rect, chosen: bool, focused: bool) {
    if chosen || focused {
        ui.painter().rect_stroke(rect, ROUND, Stroke::new(2.0, if chosen { WHITE } else { DIM }), StrokeKind::Outside);
    }
}

/// At most two lines of small text, the rest appears on hover.
pub fn two_lines(ui: &mut Ui, text: &str) {
    let mut job = egui::text::LayoutJob::simple(text.into(), TextStyle::Small.resolve(ui.style()), DIM, ui.available_width());
    job.wrap.max_rows = 2;
    let g = ui.painter().layout_job(job);
    let cut = g.elided;
    let r = ui.label(g);
    if cut {
        r.on_hover_text(text);
    }
}
