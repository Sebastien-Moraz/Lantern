//! Single-line text field (GPUI 0.2 does not provide one): keyboard input, cursor (arrows,
//! Home, End, by word with Ctrl, click), selection (Shift, Ctrl+A), clipboard (Ctrl+C, Ctrl+X,
//! Ctrl+V), Enter to submit. A text longer than the field scrolls with the cursor.
//!
//! The `TextInput` key context disables the player shortcuts while typing
//! (they are declared with the `!TextInput` condition).

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, ShapedLine, SharedString, TextAlign, TextRun, Window, canvas, div, fill, point, prelude::*,
    px, size,
};

use super::theme::{BG, ERR, LINE, T1, T3, accent, c};

/// Width and height of the cursor.
const CARET_W: f32 = 2.;
const CARET_H: f32 = 18.;

pub enum TextFieldEvent {
    Changed,
    Submit,
}

/// Cursor and other end of the selection (the same place without one), as byte offsets always
/// between two characters.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Caret {
    at: usize,
    anchor: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Move {
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
}

impl Caret {
    fn end_of(text: &str) -> Self {
        Self { at: text.len(), anchor: text.len() }
    }

    fn all_of(text: &str) -> Self {
        Self { at: text.len(), anchor: 0 }
    }

    /// The text may have been changed by something else than the field: back between two of
    /// its characters.
    fn within(self, text: &str) -> Self {
        let valid = |mut i: usize| {
            i = i.min(text.len());
            while !text.is_char_boundary(i) {
                i -= 1;
            }
            i
        };
        Self { at: valid(self.at), anchor: valid(self.anchor) }
    }

    fn selection(self) -> Range<usize> {
        self.at.min(self.anchor)..self.at.max(self.anchor)
    }

    /// Where `to` leads from the cursor.
    fn target(self, text: &str, to: Move) -> usize {
        let (before, after) = text.split_at(self.at);
        match to {
            Move::Left => before.char_indices().next_back().map_or(0, |(i, _)| i),
            Move::Right => after.chars().next().map_or(self.at, |c| self.at + c.len_utf8()),
            // the start of the word before, the end of the word after
            Move::WordLeft => {
                let word = before.trim_end();
                word.char_indices().rfind(|(_, c)| c.is_whitespace()).map_or(0, |(i, c)| i + c.len_utf8())
            }
            Move::WordRight => {
                let word = after.trim_start();
                text.len() - word.len() + word.find(char::is_whitespace).unwrap_or(word.len())
            }
            Move::Home => 0,
            Move::End => text.len(),
        }
    }

    /// Moves the cursor; `select`: the selection extends to it.
    fn go(&mut self, text: &str, to: Move, select: bool) {
        let selection = self.selection();
        self.at = match to {
            // an arrow alone leaves the selection by its own end
            Move::Left if !select && !selection.is_empty() => selection.start,
            Move::Right if !select && !selection.is_empty() => selection.end,
            _ => self.target(text, to),
        };
        if !select {
            self.anchor = self.at;
        }
    }

    /// Puts `new` in place of the selection, or at the cursor.
    fn insert(&mut self, text: &mut String, new: &str) {
        let selection = self.selection();
        text.replace_range(selection.clone(), new);
        self.at = selection.start + new.len();
        self.anchor = self.at;
    }

    /// Deletes the selection, otherwise up to where `to` leads. `false` if there was nothing.
    fn delete(&mut self, text: &mut String, to: Move) -> bool {
        if self.selection().is_empty() {
            self.at = self.target(text, to);
        }
        let some = !self.selection().is_empty();
        self.insert(text, "");
        some
    }
}

/// A password is shown as dots.
const DOT: &str = "•";

/// Place in the text shown of the byte `at` of the text.
fn shown_index(text: &str, at: usize, secret: bool) -> usize {
    if secret { text[..at].chars().count() * DOT.len() } else { at }
}

/// The other way round.
fn text_index(text: &str, shown: usize, secret: bool) -> usize {
    if !secret {
        return shown;
    }
    text.char_indices().nth(shown / DOT.len()).map_or(text.len(), |(i, _)| i)
}

/// How far a text `width` wide is scrolled in a field `view` wide, from `scroll`, for a cursor
/// at `caret` to be seen: as little as possible, and never past the end of the text.
fn scroll_to(scroll: f32, caret: f32, width: f32, view: f32) -> f32 {
    let room = (view - CARET_W).max(0.);
    scroll.clamp(caret - room, caret.max(0.)).min(width - room).max(0.)
}

/// The text as last drawn (a click finds its place in it).
#[derive(Default)]
struct Drawn {
    line: Option<ShapedLine>,
    /// Left of the field, in the window.
    left: Pixels,
    scroll: f32,
}

pub struct TextField {
    pub text: String,
    caret: Caret,
    drawn: Rc<RefCell<Drawn>>,
    /// (asked for at every rendering: it follows the language of the interface)
    placeholder: fn() -> &'static str,
    /// Password: shown as dots.
    secret: bool,
    /// No frame or background: embedded in a container (search bar).
    bare: bool,
    /// Value rejected (red border).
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
    pub fn new(placeholder: fn() -> &'static str, text: &str, cx: &mut Context<Self>) -> Self {
        Self {
            text: text.to_string(),
            caret: Caret::end_of(text),
            drawn: Default::default(),
            placeholder,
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
        self.caret = Caret::end_of(text);
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    /// Red border, or not.
    pub fn set_invalid(&mut self, invalid: bool, cx: &mut Context<Self>) {
        if self.invalid != invalid {
            self.invalid = invalid;
            cx.notify();
        }
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    /// Copies the selection. `false` if there is none, or if it is not to be read.
    fn copy(&self, cx: &mut Context<Self>) -> bool {
        let selection = self.caret.selection();
        if selection.is_empty() || self.secret {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(self.text[selection].to_string()));
        true
    }

    fn on_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let (alt, shift) = (k.modifiers.alt, k.modifiers.shift);
        let ctrl = k.modifiers.control || k.modifiers.platform;
        // (AltGr is Ctrl+Alt on some keyboards: it types characters)
        let command = ctrl && !alt;
        self.caret = self.caret.within(&self.text);
        let changed = match k.key.as_str() {
            "enter" => {
                cx.emit(TextFieldEvent::Submit);
                false
            }
            // Escape and Tab bubble up (back, navigation)
            "escape" | "tab" => return,
            "backspace" => self.caret.delete(&mut self.text, if ctrl { Move::WordLeft } else { Move::Left }),
            "delete" => self.caret.delete(&mut self.text, if ctrl { Move::WordRight } else { Move::Right }),
            // (Alt with an arrow is not for the field)
            key @ ("left" | "right" | "home" | "end") if !alt => {
                let to = match key {
                    "left" if ctrl => Move::WordLeft,
                    "left" => Move::Left,
                    "right" if ctrl => Move::WordRight,
                    "right" => Move::Right,
                    "home" => Move::Home,
                    _ => Move::End,
                };
                self.caret.go(&self.text, to, shift);
                false
            }
            "a" if command => {
                self.caret = Caret::all_of(&self.text);
                false
            }
            "c" if command => {
                self.copy(cx);
                false
            }
            "x" if command => {
                let copied = self.copy(cx);
                if copied {
                    self.caret.insert(&mut self.text, "");
                }
                copied
            }
            "v" if command => match cx.read_from_clipboard().and_then(|c| c.text()) {
                Some(t) => {
                    self.caret.insert(&mut self.text, t.lines().next().unwrap_or("").trim());
                    true
                }
                None => false,
            },
            _ => match &k.key_char {
                Some(c) if !ctrl && !alt && !c.chars().any(char::is_control) => {
                    self.caret.insert(&mut self.text, c);
                    true
                }
                _ => return,
            },
        };
        if changed {
            cx.emit(TextFieldEvent::Changed);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn on_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
        let caret = self.caret.within(&self.text);
        if e.click_count > 1 {
            self.caret = Caret::all_of(&self.text);
        } else if !self.text.is_empty() {
            let drawn = self.drawn.borrow();
            let Some(line) = &drawn.line else { return };
            let shown = line.closest_index_for_x(e.position.x - drawn.left + px(drawn.scroll));
            let at = text_index(&self.text, shown, self.secret);
            let anchor = if e.modifiers.shift { caret.anchor } else { at };
            self.caret = Caret { at, anchor }.within(&self.text);
        }
        cx.notify();
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        self.caret = self.caret.within(&self.text);
        let shown: SharedString = if self.text.is_empty() {
            SharedString::new_static((self.placeholder)())
        } else if self.secret {
            DOT.repeat(self.text.chars().count()).into()
        } else {
            // (a line break would not be drawn on one line; as many bytes: the places stay)
            self.text.replace(['\n', '\r'], " ").into()
        };
        let color = if self.text.is_empty() { c(T3) } else { c(T1) };
        let place = |at| shown_index(&self.text, at, self.secret);
        let (at, selection) = (place(self.caret.at), self.caret.selection());
        let selection = place(selection.start)..place(selection.end);
        let a = accent();
        let border = if self.invalid {
            c(ERR)
        } else if focused {
            a
        } else {
            c(LINE)
        };
        let drawn = self.drawn.clone();
        let line = canvas(
            move |bounds: Bounds<Pixels>, window, _| {
                let style = window.text_style();
                let run = TextRun {
                    len: shown.len(),
                    font: style.font(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let size = style.font_size.to_pixels(window.rem_size());
                let line = window.text_system().shape_line(shown, size, &[run], None);
                let x = |i| line.x_for_index(i) / px(1.);
                let mut drawn = drawn.borrow_mut();
                // (left alone, a field shows its start again)
                let from = if focused { drawn.scroll } else { 0. };
                let caret = if focused { x(at) } else { 0. };
                drawn.scroll = scroll_to(from, caret, line.width / px(1.), bounds.size.width / px(1.));
                drawn.left = bounds.origin.x;
                drawn.line = Some(line.clone());
                let selected = x(selection.start)..x(selection.end);
                (line, caret, selected, drawn.scroll)
            },
            move |bounds, (line, caret, selected, scroll), window, cx| {
                let left = bounds.origin.x - px(scroll);
                let middle = bounds.origin.y + bounds.size.height / 2.;
                let bar = |from: f32, width: f32, height: f32| {
                    Bounds::new(point(left + px(from), middle - px(height / 2.)), size(px(width), px(height)))
                };
                if focused && selected.end > selected.start {
                    window.paint_quad(fill(
                        bar(selected.start, selected.end - selected.start, CARET_H + 4.),
                        a.opacity(0.35),
                    ));
                }
                let height = window.line_height();
                let _ = line.paint(point(left, middle - height / 2.), height, TextAlign::Left, None, window, cx);
                if focused {
                    window.paint_quad(fill(bar(caret, CARET_W, CARET_H), a));
                }
            },
        )
        .size_full();
        div()
            .id("text-field")
            .key_context("TextInput")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .flex()
            .items_center()
            .cursor_text()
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
            // (cut inside the margins of the frame)
            .child(div().flex_1().min_w_0().h_full().overflow_hidden().child(line))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field holding `text`, whose cursor is at "|" and whose selection starts at "[".
    fn field(marked: &str) -> (String, Caret) {
        let at = marked.replace('[', "").find('|').unwrap();
        let anchor = marked.replace('|', "").find('[').unwrap_or(at);
        (marked.replace(['[', '|'], ""), Caret { at, anchor })
    }

    fn moved(marked: &str, to: Move, select: bool) -> (String, Caret) {
        let (text, mut caret) = field(marked);
        caret.go(&text, to, select);
        (text, caret)
    }

    fn deleted(marked: &str, to: Move) -> (String, Caret) {
        let (mut text, mut caret) = field(marked);
        caret.delete(&mut text, to);
        (text, caret)
    }

    #[test]
    fn the_cursor_moves_by_character_by_word_and_to_the_ends() {
        assert_eq!(moved("été|", Move::Left, false), field("ét|é"));
        assert_eq!(moved("|été", Move::Right, false), field("é|té"));
        assert_eq!(moved("|été", Move::Left, false), field("|été"));
        assert_eq!(moved("été|", Move::Right, false), field("été|"));
        assert_eq!(moved("le grand  bleu |", Move::WordLeft, false), field("le grand  |bleu "));
        assert_eq!(moved("le| grand bleu", Move::WordRight, false), field("le grand| bleu"));
        assert_eq!(moved("le gr|and", Move::Home, false), field("|le grand"));
        assert_eq!(moved("le gr|and", Move::End, false), field("le grand|"));
    }

    #[test]
    fn shift_extends_the_selection_and_an_arrow_leaves_it() {
        assert_eq!(moved("ab|cd", Move::Right, true), field("ab[c|d"));
        assert_eq!(moved("ab[c|d", Move::Home, true), field("|ab[cd"));
        assert_eq!(moved("a[bc|d", Move::Left, false), field("a|bcd"));
        assert_eq!(moved("a|bc[d", Move::Right, false), field("abc|d"));
        assert_eq!(moved("a[bc|d", Move::End, false), field("abcd|"));
        assert_eq!(Caret::all_of("été").selection(), 0..5);
    }

    #[test]
    fn typing_and_deleting_act_on_the_selection_or_at_the_cursor() {
        assert_eq!(deleted("é|té", Move::Left), field("|té"));
        assert_eq!(deleted("é|té", Move::Right), field("é|é"));
        assert_eq!(deleted("a[bc|d", Move::Left), field("a|d"));
        assert_eq!(deleted("a|bc[d", Move::Right), field("a|d"));
        assert_eq!(deleted("le grand bleu|", Move::WordLeft), field("le grand |"));
        assert_eq!(deleted("le| grand bleu", Move::WordRight), field("le| bleu"));
        // nothing there: the text did not change
        let (mut text, mut caret) = field("|ab");
        assert!(!caret.delete(&mut text, Move::Left));
        assert_eq!((text, caret), field("|ab"));

        for (before, new, after) in [("a|d", "éc", "aéc|d"), ("a[bc|d", "x", "ax|d"), ("[abc|", "", "|")] {
            let (mut text, mut caret) = field(before);
            caret.insert(&mut text, new);
            assert_eq!((text, caret), field(after));
        }
    }

    #[test]
    fn a_cursor_left_by_another_text_comes_back_inside() {
        let far = Caret { at: 40, anchor: 1 };
        assert_eq!(far.within("été"), Caret { at: 5, anchor: 0 }); // (1: inside the first "é")
        assert_eq!(far.within(""), Caret::default());
    }

    #[test]
    fn the_dots_of_a_password_stand_for_its_characters() {
        let text = "aéb";
        for (at, dots) in [(0, 0), (1, 1), (3, 2), (4, 3)] {
            assert_eq!(shown_index(text, at, true), dots * DOT.len());
            assert_eq!(text_index(text, dots * DOT.len(), true), at);
            assert_eq!((shown_index(text, at, false), text_index(text, at, false)), (at, at));
        }
    }

    #[test]
    fn a_long_text_scrolls_with_the_cursor() {
        // it fits: never scrolled
        assert_eq!(scroll_to(30., 50., 50., 100.), 0.);
        // typed at the end of a text too long: the cursor touches the right edge
        assert_eq!(scroll_to(0., 300., 300., 102.), 200.);
        // back inside: nothing moves until the cursor reaches the left edge
        assert_eq!(scroll_to(200., 250., 300., 102.), 200.);
        assert_eq!(scroll_to(200., 150., 300., 102.), 150.);
        assert_eq!(scroll_to(150., 0., 300., 102.), 0.);
        // the end was deleted: no empty space is left on the right
        assert_eq!(scroll_to(200., 220., 220., 102.), 120.);
        // not laid out yet
        assert_eq!(scroll_to(0., 0., 40., 0.), 0.);
    }
}
