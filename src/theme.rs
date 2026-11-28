//! Палітра Catppuccin (Latte для світлої теми, Mocha для темної) і збирання
//! `egui::Visuals`. Усі кольори інтерфейсу беруться звідси: `pal(ui)` повертає
//! палітру поточної теми, тому її не треба тягнути параметром через функції UI.

use eframe::egui::{self, Color32, Stroke, Theme, ThemePreference};

/// Набір кольорів однієї теми Catppuccin.
// Палітра тримається повною: overlay1, subtext1, lavender і mauve
// знадобляться на наступних етапах оформлення.
#[allow(dead_code)]
pub struct Palette {
    pub base: Color32,
    pub mantle: Color32,
    pub crust: Color32,
    pub surface0: Color32,
    pub surface1: Color32,
    pub surface2: Color32,
    pub overlay0: Color32,
    pub overlay1: Color32,
    pub subtext0: Color32,
    pub subtext1: Color32,
    pub text: Color32,
    pub blue: Color32,
    pub lavender: Color32,
    pub green: Color32,
    pub red: Color32,
    pub peach: Color32,
    pub yellow: Color32,
    pub mauve: Color32,
    /// Текст поверх акцентної заливки (`blue`): `base` у Latte, `crust` у Mocha.
    pub on_accent: Color32,
    /// Текстовий колір «успіх/Початок» із контрастом ≥4.5:1 на mantle/crust.
    pub ok_text: Color32,
    /// Текстовий колір «попередження/Кінець» із контрастом ≥4.5:1 на mantle/crust.
    pub warn_text: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub static LATTE: Palette = Palette {
    base: rgb(0xeff1f5),
    mantle: rgb(0xe6e9ef),
    crust: rgb(0xdce0e8),
    surface0: rgb(0xccd0da),
    surface1: rgb(0xbcc0cc),
    surface2: rgb(0xacb0be),
    overlay0: rgb(0x9ca0b0),
    overlay1: rgb(0x8c8fa1),
    subtext0: rgb(0x6c6f85),
    subtext1: rgb(0x5c5f77),
    text: rgb(0x4c4f69),
    blue: rgb(0x1e66f5),
    lavender: rgb(0x7287fd),
    green: rgb(0x40a02b),
    red: rgb(0xd20f39),
    peach: rgb(0xfe640b),
    yellow: rgb(0xdf8e1d),
    mauve: rgb(0x8839ef),
    on_accent: rgb(0xeff1f5),
    ok_text: rgb(0x256b15),
    warn_text: rgb(0xa83c00),
};

pub static MOCHA: Palette = Palette {
    base: rgb(0x1e1e2e),
    mantle: rgb(0x181825),
    crust: rgb(0x11111b),
    surface0: rgb(0x313244),
    surface1: rgb(0x45475a),
    surface2: rgb(0x585b70),
    overlay0: rgb(0x6c7086),
    overlay1: rgb(0x7f849c),
    subtext0: rgb(0xa6adc8),
    subtext1: rgb(0xbac2de),
    text: rgb(0xcdd6f4),
    blue: rgb(0x89b4fa),
    lavender: rgb(0xb4befe),
    green: rgb(0xa6e3a1),
    red: rgb(0xf38ba8),
    peach: rgb(0xfab387),
    yellow: rgb(0xf9e2af),
    mauve: rgb(0xcba6f7),
    on_accent: rgb(0x11111b),
    ok_text: rgb(0xa6e3a1),
    warn_text: rgb(0xfab387),
};

/// Палітра для поточного `Ui` (тема визначається прапорцем `dark_mode`).
pub fn pal(ui: &egui::Ui) -> &'static Palette {
    if ui.visuals().dark_mode {
        &MOCHA
    } else {
        &LATTE
    }
}

/// Палітра для панелей, де є лише `Context`.
pub fn pal_ctx(ctx: &egui::Context) -> &'static Palette {
    match ctx.theme() {
        Theme::Dark => &MOCHA,
        Theme::Light => &LATTE,
    }
}

/// Рядок із `settings.theme` → перевага теми. Невідоме значення = системна.
pub fn pref_from(raw: &str) -> ThemePreference {
    match raw.trim().to_ascii_lowercase().as_str() {
        "light" => ThemePreference::Light,
        "dark" => ThemePreference::Dark,
        _ => ThemePreference::System,
    }
}

/// Збирає обидві теми й вибирає активну.
pub fn apply(ctx: &egui::Context, pref: ThemePreference) {
    ctx.set_visuals_of(Theme::Light, visuals(&LATTE, false));
    ctx.set_visuals_of(Theme::Dark, visuals(&MOCHA, true));
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 7.0);
        style.spacing.button_padding = egui::vec2(11.0, 6.0);
        style.spacing.slider_width = 96.0;
        // Смуга прокрутки виділяє місце, щоб не налазила на рамку картки.
        style.spacing.scroll = egui::style::ScrollStyle::solid();
    });
    ctx.set_theme(pref);
}

fn visuals(p: &Palette, dark: bool) -> egui::Visuals {
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.dark_mode = dark;

    // Поверхні: вікно/панелі = mantle, картки = base, поля вводу = crust.
    v.panel_fill = p.mantle;
    v.window_fill = p.base;
    v.faint_bg_color = p.mantle;
    v.extreme_bg_color = p.crust;
    v.window_stroke = Stroke::new(1.0_f32, p.surface1);
    v.override_text_color = None;

    // Акцент.
    v.selection.bg_fill = p.blue;
    v.selection.stroke = Stroke::new(1.0_f32, p.on_accent);
    v.hyperlink_color = p.blue;
    v.text_cursor.stroke = Stroke::new(2.0_f32, p.blue);
    v.slider_trailing_fill = true;

    // Віджети. Рейка і ручка слайдера беруть `inactive.bg_fill` (surface1),
    // тому вона помітно темніша за фон рядка (mantle).
    let w = &mut v.widgets;

    for style in [
        &mut w.noninteractive,
        &mut w.inactive,
        &mut w.hovered,
        &mut w.active,
        &mut w.open,
    ] {
        style.corner_radius = egui::CornerRadius::same(7);
    }

    w.noninteractive.bg_fill = p.base;
    w.noninteractive.weak_bg_fill = p.base;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.surface1);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);

    w.inactive.bg_fill = p.surface1;
    w.inactive.weak_bg_fill = p.surface0;
    w.inactive.bg_stroke = Stroke::new(1.0_f32, p.surface1);
    w.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);

    w.hovered.bg_fill = p.surface2;
    w.hovered.weak_bg_fill = p.surface1;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, p.overlay0);
    w.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);

    w.active.bg_fill = p.surface2;
    w.active.weak_bg_fill = p.surface2;
    w.active.bg_stroke = Stroke::new(1.0_f32, p.blue);
    w.active.fg_stroke = Stroke::new(1.0_f32, p.text);

    w.open.bg_fill = p.surface1;
    w.open.weak_bg_fill = p.surface0;
    w.open.bg_stroke = Stroke::new(1.0_f32, p.blue);
    w.open.fg_stroke = Stroke::new(1.0_f32, p.text);

    v
}
