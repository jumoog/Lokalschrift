//! What the window looks like, in both themes, and the small controls every page is built from. The
//! values come from DESIGN.md, which took them from the toolkit the window was first built with, so
//! the window looks the way it always has.

use gpui::{
    AnyElement, AssetSource, ClickEvent, Div, ElementId, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled,
    WindowAppearance, div, prelude::FluentBuilder, px, rgb, svg,
};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;

/// Speaker names on a dark page, in the order speakers appear.
pub(super) const SPEAKER_COLORS_DARK: [u32; 8] = [
    0x6cb6ff, 0x8ddb8c, 0xf69d50, 0xdcbdfb, 0xf47067, 0x39c5cf, 0xe0c95c, 0xff9bce,
];
/// The same hues on a light page, dark enough to read.
pub(super) const SPEAKER_COLORS_LIGHT: [u32; 8] = [
    0x006eda, 0x228221, 0xb15709, 0x973bf3, 0xdd1d10, 0x207c82, 0x837019, 0xdb0070,
];
pub(super) const QUIET_GRAY_DARK: u32 = 0xa0a0a0;
pub(super) const QUIET_GRAY_LIGHT: u32 = 0x6e6e6e;
pub(super) const HINT_GRAY_DARK: u32 = 0x7c7c7c;
pub(super) const HINT_GRAY_LIGHT: u32 = 0x707070;
pub(super) const OUTLINE_DARK: u32 = 0x6e6e6e;
pub(super) const OUTLINE_LIGHT: u32 = 0x8c8c8c;
pub(super) const PANEL_DARK: u32 = 0x1b1b1b;
pub(super) const PANEL_LIGHT: u32 = 0xf8f8f8;
pub(super) const FIELD_DARK: u32 = 0x0a0a0a;
pub(super) const FIELD_LIGHT: u32 = 0xffffff;

/// Compact in the small, roomy in the large: lines in a group stay close, and groups stand apart.
pub(super) const PAGE_MARGIN: f32 = 16.0;
pub(super) const LINE_GAP: f32 = 6.0;
pub(super) const ITEM_GAP: f32 = 8.0;
pub(super) const GROUP_GAP: f32 = 20.0;
pub(super) const GRID_COLUMN_GAP: f32 = 24.0;
pub(super) const TEXT_SIZE: f32 = 13.0;
pub(super) const HEADING_SIZE: f32 = 16.0;
const CONTROL_HEIGHT: f32 = 20.0;
const RADIUS: f32 = 6.0;

/// The font everything in the window is drawn in. It's built into the program, so the window looks
/// the same on every computer.
pub(super) const FONT: &str = "Ubuntu";
const UBUNTU_LIGHT: &[u8] = include_bytes!("../../assets/fonts/Ubuntu-Light.ttf");

/// The colors of one theme.
#[derive(Clone, Copy)]
pub(super) struct Tokens {
    pub dark: bool,
    pub panel: Hsla,
    pub field: Hsla,
    pub button: Hsla,
    pub button_hover: Hsla,
    pub button_pressed: Hsla,
    pub line: Hsla,
    /// Hints and explanations around what a page is there to be read.
    pub text: Hsla,
    /// Buttons and fields, and what a page is there to be read: transcripts, summaries and tasks.
    pub reading: Hsla,
    /// Emphasis, which is brighter rather than bolder, as there's one weight.
    pub strong: Hsla,
    /// Times and deadlines, which a reader only looks at when they need them.
    pub quiet: Hsla,
    pub hint: Hsla,
    pub outline: Hsla,
    pub selection: Hsla,
    pub selection_text: Hsla,
    pub link: Hsla,
    speakers: [u32; 8],
}

pub(super) fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

impl Tokens {
    pub fn new(dark: bool) -> Self {
        if dark {
            Tokens {
                dark,
                panel: color(PANEL_DARK),
                field: color(FIELD_DARK),
                button: color(0x323232),
                button_hover: color(0x404040),
                button_pressed: color(0x4a4a4a),
                line: color(0x3c3c3c),
                text: color(0x8c8c8c),
                reading: color(0xd7d7d7),
                strong: color(0xffffff),
                quiet: color(QUIET_GRAY_DARK),
                hint: color(HINT_GRAY_DARK),
                outline: color(OUTLINE_DARK),
                selection: color(0x005c80),
                selection_text: color(0xc0deff),
                link: color(0x5aaaff),
                speakers: SPEAKER_COLORS_DARK,
            }
        } else {
            Tokens {
                dark,
                panel: color(PANEL_LIGHT),
                field: color(FIELD_LIGHT),
                button: color(0xe6e6e6),
                button_hover: color(0xdcdcdc),
                button_pressed: color(0xd0d0d0),
                line: color(0xbebebe),
                text: color(0x505050),
                reading: color(0x3c3c3c),
                strong: color(0x000000),
                quiet: color(QUIET_GRAY_LIGHT),
                hint: color(HINT_GRAY_LIGHT),
                outline: color(OUTLINE_LIGHT),
                selection: color(0x90d1ff),
                selection_text: color(0x00537d),
                link: color(0x009bff),
                speakers: SPEAKER_COLORS_LIGHT,
            }
        }
    }

    /// The theme Windows asks for.
    pub fn of(appearance: WindowAppearance) -> Self {
        Tokens::new(matches!(
            appearance,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ))
    }

    pub fn speaker(&self, index: usize) -> Hsla {
        color(self.speakers[index % self.speakers.len()])
    }
}

/// Make the controls borrowed from gpui-component, such as text fields and hover hints, look like the
/// rest of the window.
pub(super) fn apply_component_theme(t: &Tokens, cx: &mut gpui::App) {
    use gpui_component::{Theme, ThemeMode};
    Theme::change(
        if t.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    let theme = Theme::global_mut(cx);
    theme.font_family = FONT.into();
    theme.font_size = px(TEXT_SIZE);
    theme.radius = px(RADIUS);
    theme.radius_lg = px(RADIUS);
    theme.background = t.panel;
    theme.foreground = t.reading;
    theme.muted_foreground = t.hint;
    theme.border = t.line;
    theme.input = t.outline;
    theme.ring = t.selection;
    theme.selection = t.selection.opacity(0.6);
    theme.caret = t.strong;
    theme.popover = t.panel;
    theme.popover_foreground = t.text;
    // A long list shows that it scrolls, as Windows' own lists do, not only once it's being scrolled.
    Theme::set_scrollbar_mode(gpui_component::scroll::ScrollbarMode::Always, cx);
}

/// Load the font, once at the start.
pub(super) fn load_font(cx: &mut gpui::App) {
    // On failure the window falls back to the system's font.
    if let Err(error) = cx
        .text_system()
        .add_fonts(vec![Cow::Borrowed(UBUNTU_LIGHT)])
    {
        crate::log::warn(&format!("the window's font couldn't be loaded: {error}"));
    }
}

/// The few icons the window draws: a checkbox's tick, a fold's chevron and a busy spinner.
pub(super) struct Icons;

const ICONS: [(&str, &[u8]); 4] = [
    (
        "icons/check.svg",
        include_bytes!("../../assets/icons/check.svg"),
    ),
    (
        "icons/chevron-down.svg",
        include_bytes!("../../assets/icons/chevron-down.svg"),
    ),
    (
        "icons/chevron-right.svg",
        include_bytes!("../../assets/icons/chevron-right.svg"),
    ),
    (
        "icons/loader-circle.svg",
        include_bytes!("../../assets/icons/loader-circle.svg"),
    ),
];

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}

/// A control as it was drawn in the last frame, for tests to find it by what it says.
#[cfg(test)]
#[derive(Clone, Debug)]
pub(super) struct Control {
    pub kind: &'static str,
    pub label: String,
    pub key: String,
    pub enabled: bool,
}

/// What the frame being drawn holds so far: how often each control's label came up, which keeps
/// their ids apart, and, for tests, every control and text.
#[derive(Default)]
struct Frame {
    seen: HashMap<(&'static str, String), usize>,
    #[cfg(test)]
    controls: Vec<Control>,
    #[cfg(test)]
    texts: Vec<String>,
}

thread_local! {
    static FRAME: RefCell<Frame> = RefCell::new(Frame::default());
}

/// Start a frame. Ids then count from the start again, so the same control keeps its id.
pub(super) fn begin_frame() {
    FRAME.with(|frame| *frame.borrow_mut() = Frame::default());
}

/// A unique id for a control, from what it says, which tests also find it by.
pub(super) fn control_key(kind: &'static str, label: &str, enabled: bool) -> SharedString {
    FRAME.with(|frame| {
        let mut frame = frame.borrow_mut();
        let count = frame.seen.entry((kind, label.to_string())).or_insert(0);
        let key = format!("{kind}:{label}:{count}");
        *count += 1;
        #[cfg(test)]
        frame.controls.push(Control {
            kind,
            label: label.to_string(),
            key: key.clone(),
            enabled,
        });
        #[cfg(not(test))]
        let _ = enabled;
        key.into()
    })
}

/// Note a text on the page, for tests to look for.
fn shown(text: &str) {
    #[cfg(test)]
    FRAME.with(|frame| frame.borrow_mut().texts.push(text.to_string()));
    #[cfg(not(test))]
    let _ = text;
}

#[cfg(test)]
pub(super) fn drawn_controls() -> Vec<Control> {
    FRAME.with(|frame| frame.borrow().controls.clone())
}

#[cfg(test)]
pub(super) fn drawn_texts() -> Vec<String> {
    FRAME.with(|frame| frame.borrow().texts.clone())
}

/// Lets tests find a control's place on the screen by its key. Does nothing outside tests.
pub(super) trait Tagged: InteractiveElement + Sized {
    fn tagged(self, key: &SharedString) -> Self {
        #[cfg(test)]
        {
            let key = key.to_string();
            self.debug_selector(move || key)
        }
        #[cfg(not(test))]
        {
            let _ = key;
            self
        }
    }
}

impl<E: InteractiveElement> Tagged for E {}

/// Text in a color. It wraps to the width it's given.
pub(super) fn text(content: impl Into<SharedString>, color: Hsla) -> Div {
    let content = content.into();
    shown(&content);
    div().text_color(color).child(content)
}

pub(super) fn heading(content: impl Into<SharedString>, t: &Tokens) -> Div {
    text(content, t.strong).text_size(px(HEADING_SIZE))
}

/// A hover hint, the way the window shows them everywhere.
pub(super) fn hint(
    content: &'static str,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) -> gpui::AnyView {
    move |window, cx| gpui_component::tooltip::Tooltip::new(content).build(window, cx)
}

fn button_frame(
    key: SharedString,
    label: &str,
    enabled: bool,
    small: bool,
    t: &Tokens,
) -> Stateful<Div> {
    let (hover, pressed, strong) = (t.button_hover, t.button_pressed, t.strong);
    div()
        .id(ElementId::Name(key.clone()))
        .tagged(&key)
        .flex_none()
        .flex()
        .items_center()
        .h(px(CONTROL_HEIGHT))
        .px(px(if small { 4.0 } else { 8.0 }))
        .rounded(px(RADIUS))
        .border_1()
        .border_color(t.outline)
        .bg(t.button)
        .text_color(t.reading)
        .whitespace_nowrap()
        .child(SharedString::from(label.to_string()))
        .when(enabled, |this| {
            this.cursor_pointer()
                .hover(move |style| style.bg(hover).text_color(strong))
                .active(move |style| style.bg(pressed))
        })
        .when(!enabled, |this| this.opacity(0.5))
}

/// A button. While it's disabled, it's dimmed and clicking does nothing.
pub(super) fn button(
    label: &str,
    enabled: bool,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    let key = control_key("button", label, enabled);
    shown(label);
    let frame = button_frame(key, label, enabled, false, t);
    if enabled {
        frame.on_click(on_click)
    } else {
        frame
    }
}

/// A button with less room around its label, so a task's row stays one line.
pub(super) fn small_button(
    label: &str,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    let key = control_key("button", label, true);
    shown(label);
    button_frame(key, label, true, true, t).on_click(on_click)
}

/// A label that can be chosen, such as a tab or an entry in a list. Only the chosen one has a fill.
pub(super) fn selectable(
    label: &str,
    selected: bool,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    let key = control_key("button", label, true);
    shown(label);
    let (hover_fill, hover_text) = (t.button_hover, t.strong);
    div()
        .id(ElementId::Name(key.clone()))
        .tagged(&key)
        .px(px(4.0))
        .py(px(1.0))
        .rounded(px(RADIUS))
        .cursor_pointer()
        .child(SharedString::from(label.to_string()))
        .when(selected, |this| {
            this.bg(t.selection).text_color(t.selection_text)
        })
        .when(!selected, |this| {
            this.text_color(t.text)
                .hover(move |style| style.bg(hover_fill).text_color(hover_text))
        })
        .on_click(on_click)
}

/// A link inside the window, such as a meeting's title heading its tasks.
pub(super) fn link(
    label: &str,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    let key = control_key("link", label, true);
    shown(label);
    div()
        .id(ElementId::Name(key.clone()))
        .tagged(&key)
        .text_color(t.link)
        .cursor_pointer()
        .hover(|style| style.underline())
        .child(SharedString::from(label.to_string()))
        .on_click(on_click)
}

/// A link to a page on the web, opened in the browser.
pub(super) fn web_link(label: &str, url: &'static str, t: &Tokens) -> Stateful<Div> {
    link(label, t, move |_, _, cx| cx.open_url(url))
}

/// A checkbox with its label. Clicking either toggles it.
pub(super) fn checkbox(
    label: &str,
    checked: bool,
    t: &Tokens,
    on_toggle: impl Fn(&bool, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    let key = control_key("checkbox", label, true);
    shown(label);
    let strong = t.strong;
    div()
        .id(ElementId::Name(key.clone()))
        .tagged(&key)
        .flex()
        .items_center()
        .gap(px(LINE_GAP))
        .cursor_pointer()
        .text_color(t.text)
        .hover(move |style| style.text_color(strong))
        .child(
            div()
                .flex_none()
                .size(px(14.0))
                .rounded(px(3.0))
                .border_1()
                .border_color(t.outline)
                .bg(t.field)
                .flex()
                .items_center()
                .justify_center()
                .when(checked, |this| {
                    this.child(
                        svg()
                            .path("icons/check.svg")
                            .size(px(11.0))
                            .text_color(t.strong),
                    )
                }),
        )
        .when(!label.is_empty(), |this| {
            this.child(SharedString::from(label.to_string()))
        })
        .on_click(move |_, window, cx| on_toggle(&!checked, window, cx))
}

/// A thin line across the page, for its big divisions.
pub(super) fn separator(t: &Tokens) -> Div {
    div().h(px(1.0)).w_full().bg(t.line)
}

/// A thin line down the page, between two panes.
pub(super) fn vertical_separator(t: &Tokens) -> Div {
    div().w(px(1.0)).h_full().bg(t.line)
}

/// A turning circle while something is worked on.
pub(super) fn spinner(t: &Tokens) -> AnyElement {
    use gpui::{Animation, AnimationExt, Transformation, percentage};
    svg()
        .path("icons/loader-circle.svg")
        .size(px(14.0))
        .text_color(t.text)
        .with_animation(
            "spinner",
            Animation::new(std::time::Duration::from_secs(1)).repeat(),
            |icon, delta| icon.with_transformation(Transformation::rotate(percentage(delta))),
        )
        .into_any_element()
}

/// A row of controls with the usual room between them.
pub(super) fn row() -> Div {
    div().flex().flex_row().items_center().gap(px(ITEM_GAP))
}

/// A row that wraps onto more lines when its controls don't fit.
pub(super) fn wrapping_row() -> Div {
    row().flex_wrap().gap_y(px(LINE_GAP))
}

/// Lines in a group, close together.
pub(super) fn column() -> Div {
    div().flex().flex_col().gap(px(LINE_GAP))
}

/// Strong text, for a name or a heading within a page.
pub(super) fn strong(content: impl Into<SharedString>, t: &Tokens) -> Div {
    text(content, t.strong).font_weight(FontWeight::LIGHT)
}

/// Fields with a name before each, the names in a column of their own width.
pub(super) fn labeled(
    rows: Vec<(&'static str, AnyElement)>,
    name_width: f32,
    t: &Tokens,
) -> AnyElement {
    column()
        .children(rows.into_iter().map(|(name, field)| {
            row()
                .child(
                    div()
                        .w(px(name_width))
                        .flex_none()
                        .child(text(name, t.text)),
                )
                .child(field)
        }))
        .into_any_element()
}
