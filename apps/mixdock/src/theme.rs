use eframe::egui::{self, Color32, FontId, RichText, Stroke, TextStyle, Vec2};

pub const CANVAS: Color32 = Color32::from_gray(17);
pub const TEXT: Color32 = Color32::from_gray(245);
pub const MUTED: Color32 = Color32::from_gray(190);
pub const SILVER: Color32 = Color32::from_gray(224);
pub const SECONDARY: Color32 = Color32::from_gray(187);

pub fn configure(context: &egui::Context) {
    context.set_theme(egui::Theme::Dark);
    let mut style = (*context.style_of(egui::Theme::Dark)).clone();
    style.text_styles = [
        (TextStyle::Heading, crate::fonts::heading(26.0)),
        (TextStyle::Body, FontId::proportional(15.0)),
        (TextStyle::Button, crate::fonts::medium(14.0)),
        (TextStyle::Small, FontId::proportional(12.0)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
    ]
    .into();
    style.spacing.item_spacing = Vec2::new(10.0, 10.0);
    style.spacing.button_padding = Vec2::new(14.0, 8.0);
    style.spacing.interact_size.y = 36.0;
    style.spacing.slider_width = 220.0;
    style.visuals = egui::Visuals::dark();
    let visuals = &mut style.visuals;
    visuals.override_text_color = Some(TEXT);
    visuals.weak_text_color = Some(MUTED);
    visuals.panel_fill = CANVAS;
    visuals.window_fill = Color32::from_gray(38);
    visuals.extreme_bg_color = Color32::from_black_alpha(110);
    visuals.faint_bg_color = Color32::from_white_alpha(5);
    visuals.selection.bg_fill = Color32::from_gray(96);
    visuals.selection.stroke = Stroke::new(1.0, SILVER);
    visuals.hyperlink_color = SILVER;
    visuals.warn_fg_color = Color32::from_rgb(244, 197, 120);
    visuals.error_fg_color = Color32::from_rgb(255, 155, 172);
    visuals.slider_trailing_fill = true;
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = 18.into();
        widget.fg_stroke = Stroke::new(1.0, TEXT);
    }
    visuals.widgets.inactive.weak_bg_fill = Color32::from_white_alpha(14);
    visuals.widgets.inactive.bg_fill = Color32::from_gray(57);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_white_alpha(38));
    visuals.widgets.hovered.weak_bg_fill = Color32::from_white_alpha(27);
    visuals.widgets.hovered.bg_fill = Color32::from_gray(79);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, SILVER);
    visuals.widgets.active.weak_bg_fill = Color32::from_gray(98);
    visuals.widgets.active.bg_fill = Color32::from_gray(98);
    visuals.widgets.active.bg_stroke = Stroke::new(1.5, SILVER);
    visuals.window_corner_radius = 18.into();
    context.set_style_of(egui::Theme::Dark, style);
    crate::fonts::configure(context);
}

pub fn background(ui: &egui::Ui) {
    let rect = ui.max_rect();
    let painter = ui.painter();
    let mut mesh = egui::Mesh::default();
    // Broad, stationary reflections follow a soft curve like brushed liquid
    // metal. Geometry and grain are UI-only; no audio-thread resources.
    const COLUMNS: u32 = 64;
    const ROWS: u32 = 36;
    for row in 0..=ROWS {
        let y = row as f32 / ROWS as f32;
        for column in 0..=COLUMNS {
            let x = column as f32 / COLUMNS as f32;
            let sweep = x - (0.12 + 0.68 * y + 0.16 * (y * 5.0).sin());
            let luminance = 17.0 + 26.0 * (-sweep.powi(2) * 34.0).exp() + 5.0 * y;
            mesh.colored_vertex(
                rect.left_top() + egui::vec2(x * rect.width(), y * rect.height()),
                Color32::from_gray(luminance as u8),
            );
        }
    }
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let a = row * (COLUMNS + 1) + column;
            mesh.add_triangle(a, a + 1, a + COLUMNS + 2);
            mesh.add_triangle(a, a + COLUMNS + 2, a + COLUMNS + 1);
        }
    }
    painter.add(mesh);
    for (center, radius, color) in [
        (
            rect.left_top() + egui::vec2(rect.width() * 0.08, -rect.height() * 0.18),
            rect.width() * 0.7,
            Color32::from_white_alpha(45),
        ),
        (
            rect.right_bottom() + egui::vec2(-rect.width() * 0.25, rect.height() * 0.2),
            rect.width() * 0.65,
            Color32::from_white_alpha(38),
        ),
    ] {
        let mut glow = egui::Mesh::default();
        glow.colored_vertex(center, color);
        for index in 0..64 {
            let angle = std::f32::consts::TAU * index as f32 / 64.0;
            glow.colored_vertex(
                center + radius * egui::vec2(angle.cos(), angle.sin()),
                Color32::TRANSPARENT,
            );
        }
        for index in 0..64 {
            glow.add_triangle(0, index + 1, (index + 1) % 64 + 1);
        }
        painter.add(glow);
    }
    let id = egui::Id::unique("metal-grain");
    let cached = ui
        .ctx()
        .data(|data| data.get_temp::<egui::TextureHandle>(id));
    let grain = cached.unwrap_or_else(|| {
        let mut state = 0x4d69_7844_u32;
        let pixels = (0..64 * 64)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                if state & 0x8000_0000 != 0 {
                    Color32::from_white_alpha(5)
                } else {
                    Color32::from_black_alpha(8)
                }
            })
            .collect();
        let texture = ui.ctx().load_texture(
            "metal-grain",
            egui::ColorImage::new([64, 64], pixels),
            egui::TextureOptions::NEAREST_REPEAT,
        );
        ui.ctx()
            .data_mut(|data| data.insert_temp(id, texture.clone()));
        texture
    });
    painter.image(
        grain.id(),
        rect,
        egui::Rect::from_min_max(
            egui::Pos2::ZERO,
            egui::pos2(rect.width() / 64.0, rect.height() / 64.0),
        ),
        Color32::WHITE,
    );
}

pub fn card<R>(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let background = ui.painter().add(egui::Shape::Noop);
    let result = egui::Frame::new()
        .corner_radius(28)
        .inner_margin(20)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui)
        });
    ui.painter().set(
        background,
        egui::Shape::Vec(glass_shapes(
            result.response.rect,
            28.0,
            0.0,
            1.0,
            ui.pixels_per_point(),
        )),
    );
    result.inner
}

pub fn title(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).font(crate::fonts::heading(21.0)));
    if !subtitle.is_empty() {
        ui.label(RichText::new(subtitle).color(MUTED));
    }
    ui.add_space(4.0);
}

pub fn pill(ui: &mut egui::Ui, selected: bool, text: &str) -> egui::Response {
    glass_button(ui, true, selected, text, false)
}

pub fn primary(ui: &mut egui::Ui, enabled: bool, text: &str) -> egui::Response {
    glass_button(ui, enabled, true, text, true)
}

fn glass_button(
    ui: &mut egui::Ui,
    enabled: bool,
    selected: bool,
    text: &str,
    primary: bool,
) -> egui::Response {
    let background = ui.painter().add(egui::Shape::Noop);
    let response = ui.add_enabled(
        enabled,
        egui::Button::new(
            RichText::new(text)
                .color(if !enabled {
                    MUTED.gamma_multiply(0.5)
                } else if selected {
                    TEXT
                } else {
                    MUTED
                })
                .strong(),
        )
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
        .corner_radius(24)
        .min_size(if primary {
            egui::vec2(112.0, 40.0)
        } else {
            egui::vec2(0.0, 36.0)
        }),
    );
    let emphasis = if response.is_pointer_button_down_on() {
        1.3
    } else if selected || response.has_focus() {
        1.0
    } else if response.hovered() {
        0.5
    } else {
        0.0
    };
    ui.painter().set(
        background,
        egui::Shape::Vec(glass_shapes(
            response.rect,
            response.rect.height() / 2.0,
            emphasis,
            if enabled { 1.0 } else { 0.4 },
            ui.pixels_per_point(),
        )),
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.expand(2.0),
            response.rect.height() as u8 / 2 + 2,
            Stroke::new(1.5, SILVER),
            egui::StrokeKind::Outside,
        );
    }
    response
}

/// Keep epaint's DPI-aware curve subdivision, pixel alignment and edge
/// coverage. Recoloring preserves the antialias fringe instead of introducing
/// hard triangle edges as the former hand-built material mesh did.
fn shaded_shape(
    shape: egui::Shape,
    pixels_per_point: f32,
    color: impl Fn(egui::Pos2) -> Color32,
) -> egui::Shape {
    let mut tessellator =
        egui::epaint::Tessellator::new(pixels_per_point, Default::default(), [1, 1], Vec::new());
    let mut mesh = egui::Mesh::default();
    tessellator.tessellate_shape(shape, &mut mesh);
    for vertex in &mut mesh.vertices {
        let coverage = f32::from(vertex.color.a()) / 255.0;
        vertex.color = color(vertex.pos).gamma_multiply(coverage);
    }
    mesh.into()
}

/// Native material geometry derived from the reference's translucent layers
/// and multiple inset edge highlights; no texture or backdrop readback.
fn glass_shapes(
    rect: egui::Rect,
    radius: f32,
    emphasis: f32,
    opacity: f32,
    pixels_per_point: f32,
) -> Vec<egui::Shape> {
    if rect.width() < 4.0 || rect.height() < 4.0 {
        return Vec::new();
    }
    let mut shapes = vec![
        egui::epaint::Shadow {
            offset: [0, 4],
            blur: 14,
            spread: 0,
            color: Color32::from_black_alpha((30.0 * opacity) as u8),
        }
        .as_shape(rect, radius as u8)
        .into(),
    ];
    let fill_color = |position: egui::Pos2| {
        let t = ((position.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        Color32::from_rgba_unmultiplied(
            (55.0 + 35.0 * emphasis - 17.0 * t) as u8,
            (55.0 + 35.0 * emphasis - 17.0 * t) as u8,
            (55.0 + 35.0 * emphasis - 17.0 * t) as u8,
            ((225.0 + 15.0 * emphasis) * opacity) as u8,
        )
    };
    shapes.push(shaded_shape(
        egui::Shape::rect_filled(rect, radius as u8, Color32::WHITE),
        pixels_per_point,
        fill_color,
    ));
    for (inset, width, strength) in [(0.0, 1.0, 1.0), (1.5, 2.0, 0.10)] {
        shapes.push(shaded_shape(
            egui::Shape::rect_stroke(
                rect.shrink(inset),
                (radius - inset).max(0.0) as u8,
                Stroke::new(width, Color32::WHITE),
                egui::StrokeKind::Inside,
            ),
            pixels_per_point,
            |position| {
                let normal = (position - rect.center()).normalized();
                let light = (-normal.x - normal.y).max(0.0) / std::f32::consts::SQRT_2;
                let reflection = (normal.x + normal.y).max(0.0) / std::f32::consts::SQRT_2;
                let alpha = ((24.0 + 90.0 * light + 38.0 * reflection + 45.0 * emphasis)
                    * strength
                    * opacity) as u8;
                Color32::from_white_alpha(alpha)
            },
        ));
    }
    shapes
}

pub fn paint_glass(ui: &egui::Ui, rect: egui::Rect, radius: f32, selected: bool) {
    ui.painter().extend(glass_shapes(
        rect,
        radius,
        f32::from(u8::from(selected)),
        1.0,
        ui.pixels_per_point(),
    ));
}

pub fn badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.12))
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).strong().color(color));
        });
}

pub fn list_item(ui: &mut egui::Ui, selected: bool, title: &str, subtitle: &str) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 56.0), egui::Sense::click());
    paint_glass(ui, rect, 14.0, selected || response.has_focus());
    for (text, size, color, y) in [(title, 15.0, TEXT, 9.0), (subtitle, 12.0, MUTED, 33.0)] {
        let mut job = egui::text::LayoutJob::simple(
            text.to_owned(),
            FontId::proportional(size),
            color,
            rect.width() - 28.0,
        );
        job.wrap.max_rows = 1;
        let galley = ui.painter().layout_job(job);
        ui.painter()
            .galley(rect.left_top() + egui::vec2(14.0, y), galley, color);
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            selected,
            format!("{title} {subtitle}"),
        )
    });
    response
}
