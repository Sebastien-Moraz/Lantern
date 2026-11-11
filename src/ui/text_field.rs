//! Champ de texte minimal (GPUI 0.2 n'en fournit pas) : saisie au clavier, effacement,
//! collage (Ctrl+V), Entrée pour valider. Pas de curseur déplaçable ni de sélection.
//!
//! Le contexte clavier `TextInput` désactive les raccourcis du lecteur pendant la saisie
//! (ils sont déclarés avec la condition `!TextInput`).

use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton, SharedString, Window, div,
    prelude::*, px,
};

use super::theme::{BG, ERR, LINE, T1, T3, accent, c};

pub enum TextFieldEvent {
    Changed,
    Submit,
}

pub struct TextField {
    pub text: String,
    placeholder: SharedString,
    /// Mot de passe : affiché en points.
    secret: bool,
    /// Sans cadre ni fond : intégré dans un conteneur (barre de recherche).
    bare: bool,
    /// Valeur refusée (bordure rouge).
    pub invalid: bool,
    focus: FocusHandle,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextField {
    pub fn new(placeholder: impl Into<SharedString>, text: &str, cx: &mut Context<Self>) -> Self {
        Self {
            text: text.to_string(),
            placeholder: placeholder.into(),
            secret: false,
            bare: false,
            invalid: false,
            focus: cx.focus_handle(),
        }
    }

    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    pub fn secret(mut self) -> Self {
        self.secret = true;
        self
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.text = text.to_string();
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    pub fn focus(&self, window: &mut Window) {
        window.focus(&self.focus);
    }

    fn on_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let ctrl = k.modifiers.control || k.modifiers.platform;
        match k.key.as_str() {
            "enter" => cx.emit(TextFieldEvent::Submit),
            "backspace" if ctrl => {
                // efface le dernier mot
                let trimmed = self.text.trim_end();
                let cut = trimmed.rfind(' ').map_or(0, |i| i + 1);
                self.text.truncate(cut);
                cx.emit(TextFieldEvent::Changed);
            }
            "backspace" => {
                self.text.pop();
                cx.emit(TextFieldEvent::Changed);
            }
            "v" if ctrl => {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.text.push_str(t.lines().next().unwrap_or("").trim());
                    cx.emit(TextFieldEvent::Changed);
                }
            }
            // Échap et Tab remontent (retour, navigation)
            "escape" | "tab" => return,
            _ => match &k.key_char {
                Some(c) if !ctrl && !k.modifiers.alt && !c.chars().any(char::is_control) => {
                    self.text.push_str(c);
                    cx.emit(TextFieldEvent::Changed);
                }
                _ => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let shown: SharedString = if self.text.is_empty() {
            self.placeholder.clone()
        } else if self.secret {
            "•".repeat(self.text.chars().count()).into()
        } else {
            self.text.clone().into()
        };
        let a = accent();
        let border = if self.invalid {
            c(ERR)
        } else if focused {
            a
        } else {
            c(LINE)
        };
        div()
            .id("text-field")
            .key_context("TextInput")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, _| this.focus(window)))
            .w_full()
            .flex()
            .items_center()
            .cursor_text()
            .overflow_hidden()
            .when(self.bare, |d| d.h_full().text_size(px(16.)))
            .when(!self.bare, |d| {
                d.h(px(44.))
                    .px_3()
                    .rounded(px(8.))
                    .bg(c(BG))
                    .text_size(px(15.))
                    .border_1()
                    .border_color(border)
                    .when(!focused && !self.invalid, |d| d.hover(|s| s.border_color(c(0x4A5362))))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .text_color(if self.text.is_empty() { c(T3) } else { c(T1) })
                    .child(shown)
                    // curseur (barre fixe en fin de texte)
                    .when(focused, |d| d.child(div().ml(px(1.)).w(px(2.)).h(px(18.)).bg(a))),
            )
    }
}
