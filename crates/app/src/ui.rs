//! Shared chrome: colours, buttons, chips and the small text field.

use gpui::{CursorStyle, Div, FontWeight, SharedString, Stateful, div, prelude::*, px, rgb};

pub const APP_BG: u32 = 0x0E1412;
pub const PANEL: u32 = 0x141B18;
pub const PANEL_2: u32 = 0x1A231F;
pub const PANEL_3: u32 = 0x212C27;
pub const BORDER: u32 = 0x2A3630;
pub const TEXT: u32 = 0xE9F0EB;
pub const MUTED: u32 = 0x8A9C92;
pub const FAINT: u32 = 0x5F6F66;
pub const ACCENT: u32 = 0xE3B663;
pub const MINT: u32 = 0x76E3B4;
pub const CANVAS: u32 = 0xE7E8E1;

pub fn btn(label: impl Into<SharedString>, primary: bool) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(SharedString::from(format!("btn-{label}")))
        .h(px(28.))
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .cursor(CursorStyle::PointingHand)
        .bg(rgb(if primary { ACCENT } else { PANEL_3 }))
        .text_color(rgb(if primary { 0x1B1710 } else { TEXT }))
        .hover(|d| d.bg(rgb(if primary { 0xF0C778 } else { 0x2B3833 })))
        .active(|d| d.opacity(0.85))
        .child(label)
}

pub fn small_btn(label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(SharedString::from(format!("sbtn-{label}")))
        .h(px(24.))
        .px_2()
        .flex()
        .items_center()
        .rounded(px(5.))
        .text_size(px(11.))
        .cursor(CursorStyle::PointingHand)
        .bg(rgb(PANEL_3))
        .text_color(rgb(MUTED))
        .hover(|d| d.bg(rgb(0x2B3833)).text_color(rgb(TEXT)))
        .child(label)
}

pub fn ghost_btn(label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(SharedString::from(format!("gbtn-{label}")))
        .h(px(24.))
        .px_2()
        .flex()
        .items_center()
        .rounded(px(5.))
        .text_size(px(11.))
        .cursor(CursorStyle::PointingHand)
        .text_color(rgb(FAINT))
        .hover(|d| d.bg(rgb(PANEL_3)).text_color(rgb(TEXT)))
        .child(label)
}

pub fn chip(text: impl Into<SharedString>, accent: bool) -> Div {
    div()
        .h(px(22.))
        .px_2()
        .flex()
        .items_center()
        .gap_1()
        .rounded(px(11.))
        .bg(rgb(if accent { 0x24322C } else { PANEL_3 }))
        .border_1()
        .border_color(rgb(if accent { 0x35574A } else { BORDER }))
        .text_size(px(10.5))
        .text_color(rgb(if accent { MINT } else { MUTED }))
        .child(text.into())
}

pub fn rule() -> Div {
    div().h(px(1.)).w_full().bg(rgb(BORDER))
}

pub fn label(text: impl Into<SharedString>, color: u32, size: f32) -> Div {
    div()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(text.into())
}

/// Minimal single line editor painted by the caller. Focus + key handling live
/// in the owner so the same field can be reused for search and the command bar.
pub fn text_field(text: &str, placeholder: &str, focused: bool, width: Option<f32>) -> Div {
    let mut d = div()
        .h(px(30.))
        .px_2()
        .flex()
        .items_center()
        .rounded(px(6.))
        .bg(rgb(0x0B100E))
        .border_1()
        .border_color(rgb(if focused { 0x4C6B5C } else { BORDER }))
        .text_size(px(12.))
        .cursor(CursorStyle::IBeam);
    if let Some(w) = width {
        d = d.w(px(w));
    } else {
        d = d.w_full();
    }
    let shown = if text.is_empty() {
        div().text_color(rgb(FAINT)).child(placeholder.to_string())
    } else {
        div().text_color(rgb(TEXT)).child(text.to_string())
    };
    d.child(shown).child(if focused {
        div().w(px(1.5)).h(px(14.)).ml(px(1.)).bg(rgb(MINT))
    } else {
        div().w(px(0.))
    })
}

pub fn icon_dot(color: u32) -> Div {
    div().size(px(6.)).rounded(px(3.)).bg(rgb(color))
}
