//! The look of the interface. Two themes, each with a dark and a light
//! variant: Classic, a neutral slate palette with one blue accent, softly
//! rounded controls and a hairline border on everything; and Modern, a
//! flatter, quieter take — borderless controls, fainter hairlines, rounder
//! corners, a blue accent and more air, after Windows 11 and Office.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, Vec2,
};

/// Which of the themes is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeKind {
    /// The original look.
    Classic,
    /// Flat and quiet, like a commercial desktop app.
    Modern,
}

impl ThemeKind {
    pub const ALL: [ThemeKind; 2] = [ThemeKind::Classic, ThemeKind::Modern];

    /// The name shown in the menu.
    pub fn label(self) -> &'static str {
        match self {
            ThemeKind::Classic => "Classic",
            ThemeKind::Modern => "Modern",
        }
    }

    /// A word for the settings file and the `THEME` command.
    pub fn key(self) -> &'static str {
        match self {
            ThemeKind::Classic => "classic",
            ThemeKind::Modern => "modern",
        }
    }

    pub fn parse(s: &str) -> Option<ThemeKind> {
        ThemeKind::ALL
            .into_iter()
            .find(|k| k.key().eq_ignore_ascii_case(s))
    }
}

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
    /// Links, underlines, the slider fill, the text cursor: colour that
    /// carries meaning on its own against the panel, so it must read on it.
    accent: Color32,
    /// The fill under selected toggles, tabs and pills, whose text egui draws
    /// in white. Needs its own value: a bright accent that reads on a dark
    /// panel is too bright to read white text on.
    selection: Color32,
}

fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

fn palette(kind: ThemeKind, dark: bool) -> Palette {
    match (kind, dark) {
        // Modern dark, after Windows 11: layers of plain grey a step apart,
        // controls a shade lighter than the panel, hairlines barely there,
        // the fluent blue for what is selected.
        (ThemeKind::Modern, true) => Palette {
            sunken: rgb(0x191919),
            panel: rgb(0x202020),
            raised: rgb(0x282828),
            faint: rgb(0x2e2e2e),
            idle: rgb(0x2f2f2f),
            hover: rgb(0x383838),
            press: rgb(0x404040),
            line: rgb(0x313131),
            border: rgb(0x3a3a3a),
            text: rgb(0xf2f2f2),
            weak: rgb(0x9d9d9d),
            accent: rgb(0x479ef5),
            // White text on this stays above 4.5:1 (the accent itself, being
            // brighter, would fall under 3).
            selection: rgb(0x1173cf),
        },
        // Modern light, after Windows 11 and Office: white cards on a mist
        // panel, controls white at rest, the fluent blue.
        (ThemeKind::Modern, false) => Palette {
            sunken: rgb(0xfafafa),
            panel: rgb(0xf4f4f5),
            raised: rgb(0xffffff),
            faint: rgb(0xefeff1),
            idle: rgb(0xfbfbfc),
            hover: rgb(0xeeeff1),
            press: rgb(0xe3e4e8),
            line: rgb(0xe4e5e9),
            border: rgb(0xd9dadd),
            text: rgb(0x1b1c20),
            weak: rgb(0x696b72),
            accent: rgb(0x0f6cbd),
            selection: rgb(0x0f6cbd),
        },
        (_, true) => Palette {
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
            selection: rgb(0x2f6fe0),
        },
        (_, false) => Palette {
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
            selection: rgb(0x2563eb),
        },
    }
}

/// The colours and shapes of the controls.
pub fn visuals(kind: ThemeKind, dark: bool) -> egui::Visuals {
    let p = palette(kind, dark);
    let flat = kind == ThemeKind::Modern;
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    // Windows 11 shapes: crisp 4-point corners on the controls, 8 on the
    // surfaces.
    let round = CornerRadius::same(if flat { 4 } else { 6 });
    v.panel_fill = p.panel;
    v.window_fill = p.raised;
    v.extreme_bg_color = p.sunken;
    v.faint_bg_color = p.faint;
    v.code_bg_color = p.faint;
    v.window_stroke = Stroke::new(1.0_f32, p.line);
    v.window_corner_radius = CornerRadius::same(if flat { 8 } else { 10 });
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_shadow = Shadow {
        offset: [0, if flat { 12 } else { 8 }],
        blur: if flat { 32 } else { 24 },
        spread: 0,
        color: Color32::from_black_alpha(if dark {
            if flat { 120 } else { 110 }
        } else {
            if flat { 45 } else { 40 }
        }),
    };
    v.popup_shadow = Shadow {
        offset: [0, if flat { 8 } else { 6 }],
        blur: if flat { 24 } else { 18 },
        spread: 0,
        color: Color32::from_black_alpha(if dark {
            if flat { 110 } else { 100 }
        } else {
            if flat { 40 } else { 36 }
        }),
    };
    // Selected toggles and tabs: a solid fill with light text (egui draws
    // their text in the selection stroke colour). The fill is the palette's
    // selection colour, a step darker than the accent where the accent is
    // too bright to carry white text.
    v.selection.bg_fill = p.selection;
    v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    v.hyperlink_color = p.accent;
    v.slider_trailing_fill = true;
    v.striped = false;
    v.text_cursor.stroke = Stroke::new(2.0_f32, p.accent);

    // Flat the Windows 11 way: a control rests as a quiet fill with only a
    // faint edge (checkboxes and fields need one to be found at all), and
    // answers the pointer with a fill alone — no outline appears on hover,
    // where Classic thickens the border.
    let idle_stroke = if flat {
        Stroke::new(
            1.0_f32,
            p.border.gamma_multiply(if dark { 0.7 } else { 0.8 }),
        )
    } else {
        Stroke::new(1.0_f32, p.border)
    };
    let hover_stroke = if flat {
        Stroke::NONE
    } else {
        Stroke::new(1.5_f32, p.weak)
    };
    let active_stroke = Stroke::new(1.0_f32, p.accent);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    w.noninteractive.corner_radius = round;

    w.inactive.bg_fill = p.idle;
    w.inactive.weak_bg_fill = p.idle;
    w.inactive.bg_stroke = idle_stroke;
    w.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    w.inactive.corner_radius = round;

    w.hovered.bg_fill = p.hover;
    w.hovered.weak_bg_fill = p.hover;
    w.hovered.bg_stroke = hover_stroke;
    w.hovered.fg_stroke = Stroke::new(1.5_f32, p.text);
    w.hovered.corner_radius = round;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.press;
    w.active.weak_bg_fill = p.press;
    w.active.bg_stroke = active_stroke;
    w.active.fg_stroke = Stroke::new(1.5_f32, p.text);
    w.active.corner_radius = round;
    w.active.expansion = 0.0;

    w.open.bg_fill = p.hover;
    w.open.weak_bg_fill = p.hover;
    w.open.bg_stroke = if flat {
        Stroke::NONE
    } else {
        Stroke::new(1.0_f32, p.line)
    };
    w.open.fg_stroke = Stroke::new(1.0_f32, p.text);
    w.open.corner_radius = round;

    v.override_text_color = None;
    v.warn_fg_color = if dark { rgb(0xf2b94b) } else { rgb(0xb7791f) };
    v.error_fg_color = if dark { rgb(0xff6b6b) } else { rgb(0xc53030) };
    v
}

/// Spacing and text sizes.
pub fn style(kind: ThemeKind, dark: bool) -> egui::Style {
    let flat = kind == ThemeKind::Modern;
    let mut s = egui::Style {
        visuals: visuals(kind, dark),
        ..Default::default()
    };
    s.spacing.item_spacing = Vec2::new(if flat { 10.0 } else { 8.0 }, if flat { 4.0 } else { 3.0 });
    s.spacing.button_padding =
        Vec2::new(if flat { 12.0 } else { 8.0 }, if flat { 4.0 } else { 1.5 });
    s.spacing.menu_margin = Margin::same(if flat { 8 } else { 6 });
    // The top and bottom also make the title bar's padding.
    s.spacing.window_margin = Margin {
        left: if flat { 12 } else { 10 },
        right: if flat { 12 } else { 10 },
        top: if flat { 4 } else { 3 },
        bottom: if flat { 8 } else { 7 },
    };
    s.spacing.interact_size = Vec2::new(
        if flat { 36.0 } else { 32.0 },
        if flat { 22.0 } else { 18.0 },
    );
    s.spacing.indent = 16.0;
    s.spacing.scroll.bar_width = if flat { 10.0 } else { 8.0 };
    s.spacing.scroll.floating = true;
    s.spacing.slider_width = 140.0;
    s.spacing.combo_width = if flat { 130.0 } else { 120.0 };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_theme_keys() {
        assert_eq!(ThemeKind::parse("modern"), Some(ThemeKind::Modern));
        assert_eq!(ThemeKind::parse("CLASSIC"), Some(ThemeKind::Classic));
        assert_eq!(ThemeKind::parse("nope"), None);
    }

    #[test]
    fn every_theme_builds() {
        for kind in ThemeKind::ALL {
            for dark in [true, false] {
                let v = visuals(kind, dark);
                // White text sits on the selection fill (selected toggles and
                // tabs draw their text in the stroke colour): WCAG AA asks
                // 4.5 to 1 of normal text.
                let sel = contrast(Color32::WHITE, v.selection.bg_fill);
                assert!(
                    sel >= 4.5,
                    "{kind:?} dark={dark}: white on selection {sel:.2}:1"
                );
                // The accent is text on the panel (links) and a graphic (the
                // layout tab's underline): it reads as text, hold it to 4.5.
                let link = contrast(v.hyperlink_color, v.panel_fill);
                assert!(
                    link >= 4.5,
                    "{kind:?} dark={dark}: accent on panel {link:.2}:1"
                );
                // Secondary text (counts, hints, disabled buttons) too.
                let weak = contrast(v.weak_text_color(), v.panel_fill);
                assert!(
                    weak >= 4.5,
                    "{kind:?} dark={dark}: weak text on panel {weak:.2}:1"
                );
            }
        }
    }

    /// The WCAG contrast ratio between two colours, from 1 to 21.
    fn contrast(a: Color32, b: Color32) -> f32 {
        fn lum(c: Color32) -> f32 {
            let f = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        }
        let (hi, lo) = (lum(a).max(lum(b)), lum(a).min(lum(b)));
        (hi + 0.05) / (lo + 0.05)
    }
}
