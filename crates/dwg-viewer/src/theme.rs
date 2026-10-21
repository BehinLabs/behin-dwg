//! The look of the interface: a neutral slate palette with one blue accent,
//! softly rounded controls, little border, and more room around things.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, Vec2,
};

/// Whether the desktop asks for a dark colour scheme, from the settings portal
/// (`color-scheme`: 1 dark, 2 light, 0 no preference). `None` when the portal
/// does not answer in time or there is none. The wait is generous: the
/// window's own decoration query gives up after 100 ms and falls back to light.
pub fn system_prefers_dark() -> Option<bool> {
    let out = std::process::Command::new("dbus-send")
        .arg("--reply-timeout=1000")
        .arg("--print-reply=literal")
        .arg("--dest=org.freedesktop.portal.Desktop")
        .arg("/org/freedesktop/portal/desktop")
        .arg("org.freedesktop.portal.Settings.Read")
        .arg("string:org.freedesktop.appearance")
        .arg("string:color-scheme")
        .output()
        .ok()?;
    // The reply ends with the value: `   variant       variant          uint32 1`.
    let text = String::from_utf8(out.stdout).ok()?;
    match text.trim().rsplit(' ').next()? {
        "1" => Some(true),
        "2" => Some(false),
        _ => None,
    }
}

struct Palette {
    /// Behind everything (the canvas surround, text fields, scroll troughs).
    sunken: Color32,
    /// Side panels and bars.
    panel: Color32,
    /// Windows and menus.
    raised: Color32,
    /// Alternate rows, faint fills.
    faint: Color32,
    /// Idle, hovered and pressed controls.
    idle: Color32,
    hover: Color32,
    press: Color32,
    /// Hairlines between areas and around controls.
    line: Color32,
    /// The outline of an idle control.
    border: Color32,
    text: Color32,
    weak: Color32,
    accent: Color32,
}

fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            sunken: rgb(0x0f1115),
            panel: rgb(0x16181d),
            raised: rgb(0x1c1f26),
            faint: rgb(0x20242c),
            idle: rgb(0x232730),
            hover: rgb(0x2c313c),
            press: rgb(0x363c49),
            line: rgb(0x383e4b),
            border: rgb(0x3b4150),
            text: rgb(0xd9dce3),
            weak: rgb(0x8d95a3),
            accent: rgb(0x4c8dff),
        }
    } else {
        Palette {
            sunken: rgb(0xffffff),
            panel: rgb(0xf4f5f7),
            raised: rgb(0xffffff),
            faint: rgb(0xe8ebf0),
            idle: rgb(0xe6e9ee),
            hover: rgb(0xdadee6),
            press: rgb(0xcdd3dd),
            line: rgb(0xc9cfd9),
            border: rgb(0xbcc3ce),
            text: rgb(0x1f2430),
            weak: rgb(0x6b7385),
            accent: rgb(0x2563eb),
        }
    }
}

/// The colours and shapes of the controls.
pub fn visuals(dark: bool) -> egui::Visuals {
    let p = palette(dark);
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let round = CornerRadius::same(6);
    v.panel_fill = p.panel;
    v.window_fill = p.raised;
    v.extreme_bg_color = p.sunken;
    v.faint_bg_color = p.faint;
    v.code_bg_color = p.faint;
    v.window_stroke = Stroke::new(1.0_f32, p.line);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 110 } else { 40 }),
    };
    v.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 100 } else { 36 }),
    };
    // Selected toggles and tabs: a solid accent with light text (egui draws
    // their text in the selection stroke colour).
    v.selection.bg_fill = if dark { rgb(0x2f6fe0) } else { rgb(0x2563eb) };
    v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    v.hyperlink_color = p.accent;
    v.slider_trailing_fill = true;
    v.striped = false;
    v.text_cursor.stroke = Stroke::new(2.0_f32, p.accent);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    w.noninteractive.corner_radius = round;

    w.inactive.bg_fill = p.idle;
    w.inactive.weak_bg_fill = p.idle;
    w.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
    w.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    w.inactive.corner_radius = round;

    w.hovered.bg_fill = p.hover;
    w.hovered.weak_bg_fill = p.hover;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, p.weak);
    w.hovered.fg_stroke = Stroke::new(1.5_f32, p.text);
    w.hovered.corner_radius = round;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.press;
    w.active.weak_bg_fill = p.press;
    w.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
    w.active.fg_stroke = Stroke::new(1.5_f32, p.text);
    w.active.corner_radius = round;
    w.active.expansion = 0.0;

    w.open.bg_fill = p.hover;
    w.open.weak_bg_fill = p.hover;
    w.open.bg_stroke = Stroke::new(1.0_f32, p.line);
    w.open.fg_stroke = Stroke::new(1.0_f32, p.text);
    w.open.corner_radius = round;

    v.override_text_color = None;
    v.warn_fg_color = if dark { rgb(0xf2b94b) } else { rgb(0xb7791f) };
    v.error_fg_color = if dark { rgb(0xff6b6b) } else { rgb(0xc53030) };
    v
}

/// Spacing and text sizes.
pub fn style(dark: bool) -> egui::Style {
    let mut s = egui::Style {
        visuals: visuals(dark),
        ..Default::default()
    };
    s.spacing.item_spacing = Vec2::new(8.0, 3.0);
    s.spacing.button_padding = Vec2::new(8.0, 1.5);
    s.spacing.menu_margin = Margin::same(6);
    // The top and bottom also make the title bar's padding.
    s.spacing.window_margin = Margin {
        left: 10,
        right: 10,
        top: 3,
        bottom: 7,
    };
    s.spacing.interact_size = Vec2::new(32.0, 18.0);
    s.spacing.indent = 16.0;
    s.spacing.scroll.bar_width = 8.0;
    s.spacing.scroll.floating = true;
    s.spacing.slider_width = 140.0;
    s.spacing.combo_width = 120.0;
    s.spacing.tooltip_width = 360.0;
    s.interaction.tooltip_delay = 0.4;
    let prop = |size: f32| FontId::new(size, FontFamily::Proportional);
    s.text_styles = [
        (TextStyle::Heading, prop(15.0)),
        (TextStyle::Body, prop(13.0)),
        (TextStyle::Button, prop(13.0)),
        (TextStyle::Small, prop(11.5)),
        (
            TextStyle::Monospace,
            FontId::new(12.5, FontFamily::Monospace),
        ),
    ]
    .into();
    s
}
