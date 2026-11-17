//! Power BI flavoured light chrome: pane headers, tabs, fields and chips.

use crate::icons::{self, Icon};
use gpui::{CursorStyle, Div, FontWeight, SharedString, Stateful, div, prelude::*, px, rgb};

pub const RIBBON: u32 = 0xF3F2F1;
pub const RIBBON_ALT: u32 = 0xFAF9F8;
pub const PANE: u32 = 0xF3F2F1;
pub const CARD: u32 = 0xFFFFFF;
pub const CANVAS: u32 = 0xE8E6E3;
pub const BORDER: u32 = 0xE1DFDD;
pub const BORDER_STRONG: u32 = 0xC8C6C4;
pub const TEXT: u32 = 0x252423;
pub const MUTED: u32 = 0x605E5C;
pub const FAINT: u32 = 0x8A8886;
pub const HOVER: u32 = 0xEDEBE9;
pub const ACTIVE: u32 = 0xE1DFDD;
pub const ACCENT: u32 = 0xF2C811;
pub const BLUE: u32 = 0x118DFF;
pub const RED: u32 = 0xD64550;

pub fn group_rule() -> Div {
    div().w(px(1.)).h(px(66.)).bg(rgb(BORDER)).mx(px(4.))
}

pub fn tab(id: impl Into<SharedString>, label: &'static str, active: bool) -> Stateful<Div> {
    let id = id.into();
    let mut d = div()
        .id(id)
        .h(px(30.))
        .px(px(12.))
        .flex()
        .items_center()
        .cursor(CursorStyle::PointingHand)
        .text_size(px(12.))
        .text_color(rgb(if active { TEXT } else { MUTED }))
        .hover(|x| x.bg(rgb(HOVER)));
    if active {
        d = d
            .bg(rgb(RIBBON_ALT))
            .font_weight(FontWeight::SEMIBOLD)
            .border_b_2()
            .border_color(rgb(ACCENT));
    }
    d.child(label)
}

pub fn pane_header(title: &'static str, icon: Icon) -> Div {
    div()
        .h(px(34.))
        .px(px(10.))
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(icons::icon(icon, 14.0, icons::CHARCOAL))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT))
                        .child(title),
                ),
        )
}

pub fn pane_btn(id: impl Into<SharedString>, icon: Icon, active: bool) -> Stateful<Div> {
    let mut d = div()
        .id(id.into())
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .cursor(CursorStyle::PointingHand)
        .hover(|x| x.bg(rgb(HOVER)));
    if active {
        d = d.bg(rgb(ACTIVE));
    }
    d.child(icons::icon(icon, 14.0, icons::MUTED))
}

pub fn pill(text: impl Into<SharedString>, tint: u32, bg: u32) -> Div {
    div()
        .h(px(22.))
        .px(px(7.))
        .flex()
        .items_center()
        .gap_1()
        .rounded(px(11.))
        .bg(rgb(bg))
        .text_size(px(10.5))
        .text_color(rgb(tint))
        .child(text.into())
}

pub fn text_field(text: &str, placeholder: &str, focused: bool, height: f32) -> Div {
    let shown = if text.is_empty() {
        div().text_color(rgb(FAINT)).child(placeholder.to_string())
    } else {
        div().text_color(rgb(TEXT)).child(text.to_string())
    };
    div()
        .h(px(height))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(2.))
        .border_1()
        .border_color(rgb(if focused { BLUE } else { BORDER_STRONG }))
        .bg(rgb(CARD))
        .text_size(px(12.))
        .cursor(CursorStyle::IBeam)
        .child(shown)
        .child(if focused {
            div()
                .w(px(1.0))
                .h(px(height * 0.5))
                .ml(px(1.))
                .bg(rgb(TEXT))
        } else {
            div().w(px(0.))
        })
}

pub fn divider() -> Div {
    div().h(px(1.)).w_full().bg(rgb(BORDER))
}

pub fn chevron(expanded: bool) -> Div {
    div()
        .size(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .child(icons::icon(
            if expanded {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            },
            10.0,
            icons::MUTED,
        ))
}
