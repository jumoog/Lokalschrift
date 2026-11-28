//! Text fields. Each page keeps what's typed in a plain `String`, as it always has, and a field shows
//! that string and writes back to it. So the logic never deals with the field itself, and setting the
//! string, such as clearing it after adding something, also clears the field.

use super::look::{Tagged, Tokens, control_key};
use gpui::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, Window, div, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use std::collections::HashMap;

/// Every text field in the window, by what it's for.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum FieldId {
    HistorySearch,
    Phrase,
    Replacement,
    MeetingSearch,
    Title,
    SpeakerName,
    NewWho,
    NewWhat,
    NewDue,
    EditWho,
    EditWhat,
    EditDue,
    TaskSearch,
    Wrong,
    Right,
    ServerUrl,
    ServerModel,
    ServerKey,
    Passphrase,
    Repeat,
    RestorePassphrase,
}

/// A view with text fields.
pub(super) trait Fields: Sized + 'static {
    fn inputs(&mut self) -> &mut HashMap<FieldId, Entity<InputState>>;
    /// The string a field shows and writes to, if the view has that field right now.
    fn text_mut(&mut self, id: FieldId) -> Option<&mut String>;
    /// Something was typed into the field.
    fn edited(&mut self, _id: FieldId) {}
    /// The field lost the keyboard.
    fn left(&mut self, _id: FieldId) {}
}

/// How a field is laid out.
pub(super) struct FieldLook {
    pub placeholder: &'static str,
    /// A passphrase or key, shown as dots.
    pub masked: bool,
    /// None fills the width it's given.
    pub width: Option<f32>,
}

impl FieldLook {
    pub fn new(placeholder: &'static str) -> Self {
        FieldLook {
            placeholder,
            masked: false,
            width: None,
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }
}

/// A one-line text field, showing what the view holds for `id`.
pub(super) fn field<V: Fields>(
    view: &mut V,
    id: FieldId,
    look: FieldLook,
    t: &Tokens,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let text = view.text_mut(id).map(|s| s.clone()).unwrap_or_default();
    let state = match view.inputs().get(&id) {
        Some(state) => state.clone(),
        None => {
            let placeholder = SharedString::from(look.placeholder);
            let masked = look.masked;
            // No right-click menu: its words would be English, and the keys do the same.
            let state = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .masked(masked)
                    .context_menu(false)
            });
            cx.subscribe_in(
                &state,
                window,
                move |view: &mut V, state, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        let value = state.read(cx).value().to_string();
                        if let Some(text) = view.text_mut(id) {
                            *text = value;
                        }
                        view.edited(id);
                        cx.notify();
                    }
                    InputEvent::Blur => {
                        view.left(id);
                        cx.notify();
                    }
                    _ => {}
                },
            )
            .detach();
            view.inputs().insert(id, state.clone());
            state
        }
    };
    // The string changed without typing, such as being cleared once what it held was added.
    if state.read(cx).value().as_ref() != text {
        state.update(cx, |state, cx| state.set_value(text, window, cx));
    }
    let key = control_key(
        if look.masked { "password" } else { "input" },
        look.placeholder,
        true,
    );
    let frame = div()
        .id(gpui::ElementId::Name(key.clone()))
        .tagged(&key)
        .h(px(20.0))
        .flex_none();
    let frame = match look.width {
        Some(width) => frame.w(px(width)),
        None => frame.w_full(),
    };
    frame
        .child(
            // `Input::h` only sizes multi-line inputs, and otherwise the field takes
            // gpui-component's own height of 2rem, 26px here, which covers the gap below it.
            Styled::h(Input::new(&state), px(20.0))
                .px(px(4.0))
                .py(px(0.0))
                .text_size(px(super::look::TEXT_SIZE))
                .bg(t.field)
                .border_color(t.outline)
                .text_color(t.reading),
        )
        .into_any_element()
}
