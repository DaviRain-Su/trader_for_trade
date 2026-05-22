//! Minimal single-line text input: tracks a focus handle + a content buffer.
//!
//! Deliberately not a full input (no IME, selection, or clipboard). Key events
//! reach it only while its focus handle is focused, so the owning view routes
//! `on_key_down` straight into [`TextField::on_key`].

use gpui::{FocusHandle, KeyDownEvent, SharedString};

pub struct TextField {
    pub focus: FocusHandle,
    pub content: String,
    pub placeholder: SharedString,
}

impl TextField {
    pub fn new(focus: FocusHandle, placeholder: impl Into<SharedString>) -> Self {
        Self {
            focus,
            content: String::new(),
            placeholder: placeholder.into(),
        }
    }

    pub fn prefilled(
        focus: FocusHandle,
        placeholder: impl Into<SharedString>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            focus,
            content: content.into(),
            placeholder: placeholder.into(),
        }
    }

    /// Apply a key event. Returns `true` when Enter was pressed so the caller
    /// can submit.
    pub fn on_key(&mut self, ev: &KeyDownEvent) -> bool {
        let ks = &ev.keystroke;
        match ks.key.as_str() {
            "enter" => return true,
            "backspace" => {
                self.content.pop();
            }
            "escape" => {}
            _ => {
                let m = &ks.modifiers;
                // Ignore shortcuts (cmd/ctrl/fn); accept ordinary typed chars.
                if !m.control && !m.platform && !m.function {
                    if let Some(c) = &ks.key_char {
                        if !c.is_empty() && c.chars().all(|ch| !ch.is_control()) {
                            self.content.push_str(c);
                        }
                    }
                }
            }
        }
        false
    }
}
