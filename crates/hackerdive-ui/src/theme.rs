//! Hacker Dive's dark palette and the small building blocks shared by its screens.

use rune::{col, row, text, Color, El, TextStyle};
use rune_kit::Kit;

pub const TRACKING: f32 = -0.06;

pub fn bg_void() -> Color { Color::srgb(0x000000) }
pub fn bg_surface() -> Color { Color::srgb(0x09090B) }
pub fn bg_elevated() -> Color { Color::srgb(0x141417) }
pub fn bg_hover() -> Color { Color::srgb(0x1E1E22) }
pub fn bg_code() -> Color { Color::srgb(0x050507) }
pub fn border_subtle() -> Color { Color::srgb(0x1B1B1F) }
pub fn border_strong() -> Color { Color::srgb(0x2C2C32) }
pub fn text_primary() -> Color { Color::srgb(0xFAFAFA) }
pub fn text_muted() -> Color { Color::srgb(0xA4A4AC) }
pub fn text_dim() -> Color { Color::srgb(0x73737C) }
/// Hacker Dive's signal green, used sparingly for "ready" and progress.
pub fn accent() -> Color { Color::srgb(0x3DDC84) }
pub fn warn() -> Color { Color::srgb(0xF5B14C) }
pub fn danger() -> Color { Color::srgb(0xFF6B6B) }
pub fn info() -> Color { Color::srgb(0x7AA7FF) }

pub fn inter(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).tracking(size * TRACKING)
}

/// The same kit the companion window uses, so the Models page matches it exactly.
pub fn kit() -> Kit {
    let mut k = rune_theme_opencode::kit(true).clone();
    let ty = &mut k.ty;
    for style in [&mut ty.ui, &mut ty.ui_medium, &mut ty.ui_compact, &mut ty.small, &mut ty.small_medium,
        &mut ty.body, &mut ty.body_medium, &mut ty.text_small, &mut ty.text_small_medium, &mut ty.text_xsmall,
        &mut ty.text_xsmall_medium, &mut ty.mono] {
        *style = inter(style.size, style.weight).lh(style.line_height);
    }
    k.c.page = bg_void();
    k.c.bg_base = bg_surface();
    k.c.bg_deep = bg_code();
    k.c.layer_01 = bg_surface();
    k.c.layer_02 = bg_elevated();
    k.c.layer_03 = bg_hover();
    k.c.layer_04 = Color::srgb(0x303033);
    k.c.bg_button_neutral = bg_elevated();
    k.c.bg_contrast = Color::srgb(0xFAFAFA);
    k.c.text_contrast = Color::srgb(0x0A0A0A);
    k.c.icon_contrast = Color::srgb(0x0A0A0A);
    k.c.border_muted = Color::srgb(0x202022);
    k.c.border_base = border_subtle();
    k.c.border_strong = border_strong();
    k.c.border_focus = text_primary();
    k.c.text_base = text_primary();
    k.c.text_muted = text_muted();
    k.c.text_faint = text_dim();
    k.c.bg_accent = text_primary();
    k.c.text_accent = text_primary();
    k.c.icon_base = text_primary();
    k.c.icon_muted = text_muted();
    k.c.icon_accent = text_primary();
    k
}

pub fn card(title: &str, subtitle: Option<&str>, content: El) -> El {
    let mut head = col().gap(3.0).child(text(title.to_string()).font(inter(13.5, 600.0).lh(17.0)).color(text_primary()));
    if let Some(sub) = subtitle {
        head = head.child(text(sub.to_string()).font(inter(11.5, 400.0).lh(15.0)).color(text_dim()).wrap());
    }
    col()
        .w_full()
        .px(16.0)
        .py(16.0)
        .gap(12.0)
        .radius(12.0)
        .fill(bg_surface())
        .border(1.0, border_subtle())
        .child(head)
        .child(content)
}

pub fn label(s: &str) -> El {
    text(s.to_string()).font(inter(11.5, 500.0).lh(14.0)).color(text_muted())
}

pub fn small(s: impl Into<String>, color: Color) -> El {
    text(s.into()).font(inter(11.5, 400.0).lh(15.0)).color(color)
}

pub fn pill(s: &str, color: Color) -> El {
    row()
        .px(7.0)
        .py(2.0)
        .radius(999.0)
        .fill(color.alpha(0.12))
        .border(1.0, color.alpha(0.35))
        .child(text(s.to_string()).font(inter(10.5, 600.0).lh(13.0)).color(color))
}

pub fn dot(color: Color) -> El {
    rune::el().w(7.0).h(7.0).radius(4.0).fill(color)
}

/// A thin progress bar; `fraction` from 0 to 1.
pub fn progress(fraction: f32, color: Color) -> El {
    let f = fraction.clamp(0.0, 1.0);
    let mut bar = row().w_full().h(5.0).radius(3.0).fill(bg_hover());
    if f > 0.0 {
        bar = bar.child(rune::el().h(5.0).radius(3.0).fill(color).grow(f).shrink().min_w(0.0));
    }
    if f < 1.0 {
        bar = bar.child(rune::el().h(5.0).grow(1.0 - f).shrink().min_w(0.0));
    }
    bar
}
