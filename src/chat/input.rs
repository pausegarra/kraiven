use std::{ops::Range, rc::Rc};

use gpui::{prelude::*, *};
use unicode_segmentation::UnicodeSegmentation;

use crate::ui::{ACCENT, MONO, MUTED};

actions!(
    kraiven_text,
    [
        Backspace,
        ForwardDelete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectAll,
        Home,
        End,
        DocumentStart,
        DocumentEnd,
        Paste,
        Cut,
        Copy,
        Return,
        Steer,
        NewLine,
        Complete,
        Dismiss,
        Undo,
        Redo,
    ]
);

pub fn bind_keys(cx: &mut App) {
    let context = Some("KraivenText");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", ForwardDelete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
        KeyBinding::new("alt-left", WordLeft, context),
        KeyBinding::new("alt-right", WordRight, context),
        KeyBinding::new("cmd-a", SelectAll, context),
        KeyBinding::new("cmd-c", Copy, context),
        KeyBinding::new("cmd-v", Paste, context),
        KeyBinding::new("cmd-x", Cut, context),
        KeyBinding::new("cmd-z", Undo, context),
        KeyBinding::new("cmd-shift-z", Redo, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("cmd-left", Home, context),
        KeyBinding::new("cmd-right", End, context),
        KeyBinding::new("cmd-up", DocumentStart, context),
        KeyBinding::new("cmd-down", DocumentEnd, context),
        KeyBinding::new("enter", Return, context),
        KeyBinding::new("cmd-enter", Steer, Some("KraivenComposer")),
        KeyBinding::new("shift-enter", NewLine, context),
        KeyBinding::new("tab", Complete, Some("KraivenComposer")),
        KeyBinding::new("escape", Dismiss, Some("KraivenComposer")),
        KeyBinding::new("escape", Dismiss, Some("KraivenPicker")),
        KeyBinding::new("escape", Dismiss, Some("KraivenChat")),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    SingleLine,
    Composer,
    Editor,
    Multiline,
    Picker,
    Secret,
    ReadOnly,
}

pub enum InputEvent {
    Changed,
    SelectionChanged,
    Submit,
    Steer,
    Previous,
    Next,
    Complete,
    Dismiss,
    PasteImages(Vec<Image>),
    Link(String),
}

impl EventEmitter<InputEvent> for TextInput {}

struct InputEdit {
    range: Range<usize>,
    removed: String,
    inserted: String,
}

pub struct TextInput {
    mode: InputMode,
    focus: FocusHandle,
    value: String,
    line_starts: Vec<usize>,
    editor_width: Pixels,
    placeholder: SharedString,
    label: SharedString,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, String)>,
    pressed_link: Option<usize>,
    completion: bool,
    dismissal: bool,
    selection: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    geometry: Option<Rc<Geometry>>,
    offset: Point<Pixels>,
    selecting: bool,
    reveal_caret: bool,
    history: Vec<InputEdit>,
    history_index: usize,
}

impl TextInput {
    pub fn new(
        mode: InputMode,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            mode,
            focus: cx.focus_handle().tab_stop(mode != InputMode::ReadOnly),
            value: String::new(),
            line_starts: vec![0],
            editor_width: px(0.),
            placeholder: placeholder.into(),
            label: SharedString::default(),
            highlights: Vec::new(),
            links: Vec::new(),
            pressed_link: None,
            completion: false,
            dismissal: false,
            selection: 0..0,
            reversed: false,
            marked: None,
            geometry: None,
            offset: point(px(0.), px(0.)),
            selecting: false,
            reveal_caret: false,
            history: Vec::new(),
            history_index: 0,
        }
    }

    pub fn value(&self) -> &str {
        &self.value
    }
    pub fn caret(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }
    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }
    pub fn is_composing(&self) -> bool {
        self.marked.is_some()
    }

    pub fn set_value(&mut self, value: impl Into<String>, cx: &mut Context<Self>) {
        let value = value.into();
        if self.value == value {
            return;
        }
        self.value = value;
        self.index_lines();
        self.editor_width = px(0.);
        self.selection = self.value.len()..self.value.len();
        self.marked = None;
        self.reversed = false;
        self.offset = point(px(0.), px(0.));
        self.history.clear();
        self.history_index = 0;
        self.reveal_caret = true;
        cx.notify();
    }

    pub fn set_placeholder(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = text.into();
        cx.notify();
    }

    pub fn set_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.label = label.into();
        cx.notify();
    }

    pub(super) fn set_rich(
        &mut self,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
        links: Vec<(Range<usize>, String)>,
        cx: &mut Context<Self>,
    ) {
        if self.highlights != highlights || self.links != links {
            self.highlights = highlights;
            self.links = links;
            cx.notify();
        }
    }

    pub(super) fn set_suggestions(&mut self, completion: bool, dismissal: bool) {
        self.completion = completion;
        self.dismissal = dismissal;
    }

    pub fn set_caret(&mut self, byte: usize, cx: &mut Context<Self>) {
        self.select(byte, false, cx);
    }

    fn select(&mut self, byte: usize, extend: bool, cx: &mut Context<Self>) {
        let byte = self.value.floor_char_boundary(byte.min(self.value.len()));
        let anchor = if !extend {
            byte
        } else if self.reversed {
            self.selection.end
        } else {
            self.selection.start
        };
        self.reversed = byte < anchor;
        self.selection = anchor.min(byte)..anchor.max(byte);
        self.reveal_caret = true;
        cx.emit(InputEvent::SelectionChanged);
        cx.notify();
    }

    fn index_lines(&mut self) {
        if self.mode != InputMode::Editor {
            return;
        }
        self.line_starts.clear();
        self.line_starts.push(0);
        self.line_starts.extend(
            self.value
                .bytes()
                .enumerate()
                .filter_map(|(index, byte)| (byte == b'\n').then_some(index + 1)),
        );
    }

    fn previous(&self) -> usize {
        self.value[..self.caret()]
            .grapheme_indices(true)
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0)
    }

    fn next(&self) -> usize {
        let caret = self.caret();
        self.value[caret..]
            .grapheme_indices(true)
            .nth(1)
            .map(|(index, _)| caret + index)
            .unwrap_or(self.value.len())
    }

    pub fn move_vertical(&mut self, direction: i32, extend: bool, cx: &mut Context<Self>) {
        if let Some(geometry) = &self.geometry {
            if let Some(pos) = geometry.position(self.caret()) {
                let mut target = pos;
                target.y += geometry.line_height * direction as f32 + px(1.);
                let next = geometry.index(target, self.value.len());
                self.select(next, extend, cx);
            }
        }
    }

    fn update_text(
        &mut self,
        range: Range<usize>,
        text: &str,
        record: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode == InputMode::ReadOnly {
            return;
        }
        if record && self.value[range.clone()] != *text {
            self.history.truncate(self.history_index);
            self.history.push(InputEdit {
                range: range.clone(),
                removed: self.value[range.clone()].to_owned(),
                inserted: text.to_owned(),
            });
            self.history_index = self.history.len();
        }
        let end = range.start + text.len();
        self.value.replace_range(range, text);
        self.index_lines();
        self.selection = end..end;
        self.reversed = false;
        self.reveal_caret = true;
        window.notify_text_input_changed(&self.focus);
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, text, window, cx);
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.history_index.checked_sub(1) {
            let item = &self.history[index];
            let range = item.range.start..item.range.start + item.inserted.len();
            let text = item.removed.clone();
            self.history_index = index;
            self.update_text(range, &text, false, window, cx);
        }
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = self.history.get(self.history_index) {
            let range = item.range.clone();
            let text = item.inserted.clone();
            self.history_index += 1;
            self.update_text(range, &text, false, window, cx);
        }
    }

    fn key_backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            self.select(self.previous(), true, cx);
        }
        self.insert("", window, cx);
    }

    fn key_delete(&mut self, _: &ForwardDelete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            self.select(self.next(), true, cx);
        }
        self.insert("", window, cx);
    }

    fn key_left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.select(
            if self.selection.is_empty() {
                self.previous()
            } else {
                self.selection.start
            },
            false,
            cx,
        );
    }

    fn key_right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.select(
            if self.selection.is_empty() {
                self.next()
            } else {
                self.selection.end
            },
            false,
            cx,
        );
    }

    fn keyboard_return(&mut self, _: &Return, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            cx.propagate();
            return;
        }
        match self.mode {
            InputMode::Editor | InputMode::Multiline => self.insert("\n", window, cx),
            InputMode::ReadOnly => cx.propagate(),
            _ => cx.emit(InputEvent::Submit),
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if self.mode == InputMode::Composer {
            let images = item
                .entries()
                .iter()
                .filter_map(|entry| match entry {
                    ClipboardEntry::Image(image) => Some(image.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>();
            if !images.is_empty() {
                cx.emit(InputEvent::PasteImages(images));
                return;
            }
        }
        if let Some(text) = item.text() {
            self.insert(&text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if self.mode != InputMode::Secret && !self.selection.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.value[self.selection.clone()].to_owned(),
            ));
        } else {
            cx.propagate();
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        window.request_virtual_keyboard();
        let Some(geometry) = &self.geometry else {
            return;
        };
        let index = geometry.index(event.position, self.value.len());
        self.selecting = true;
        self.pressed_link = self
            .links
            .iter()
            .position(|(range, _)| range.contains(&index));
        self.select(index, event.modifiers.shift, cx);
        if event.click_count == 2 {
            if let Some((start, word)) = self
                .value
                .split_word_bound_indices()
                .find(|(start, word)| *start <= index && index < start + word.len())
            {
                self.selection = start..start + word.len();
            }
        } else if event.click_count >= 3 {
            self.selection = line_start(&self.value, index)..line_end(&self.value, index);
        }
        cx.notify();
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.selecting = false;
        if let Some(link) = self.pressed_link.take()
            && self.selection.is_empty()
            && let Some(geometry) = &self.geometry
            && let Some((range, target)) = self.links.get(link)
            && range.contains(&geometry.index(event.position, self.value.len()))
        {
            cx.emit(InputEvent::Link(target.clone()));
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting
            && let Some(geometry) = &self.geometry
        {
            self.select(geometry.index(event.position, self.value.len()), true, cx);
        }
    }

    fn utf16_to_byte(&self, offset: usize) -> usize {
        byte_for_unit(&self.value, offset, true)
    }
    fn byte_to_utf16(&self, offset: usize) -> usize {
        self.value[..offset].encode_utf16().count()
    }
    fn range_from_utf16(&self, range: Range<usize>) -> Range<usize> {
        self.utf16_to_byte(range.start)..self.utf16_to_byte(range.end)
    }
    fn range_to_utf16(&self, range: Range<usize>) -> Range<usize> {
        self.byte_to_utf16(range.start)..self.byte_to_utf16(range.end)
    }
}

fn line_start(text: &str, caret: usize) -> usize {
    text[..caret].rfind('\n').map_or(0, |index| index + 1)
}
fn line_end(text: &str, caret: usize) -> usize {
    text[caret..]
        .find('\n')
        .map_or(text.len(), |index| caret + index)
}

fn byte_for_unit(text: &str, offset: usize, utf16: bool) -> usize {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        if units >= offset {
            return index;
        }
        units += if utf16 { ch.len_utf16() } else { 1 };
    }
    text.len()
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(range);
        *actual = Some(self.range_to_utf16(range.clone()));
        Some(self.value[range].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(self.selection.clone()),
            reversed: self.reversed,
        })
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.value.encode_utf16().count())
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|range| self.range_to_utf16(range))
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.range_from_utf16(range))
            .or(self.marked.take())
            .unwrap_or(self.selection.clone());
        let single = matches!(
            self.mode,
            InputMode::SingleLine | InputMode::Picker | InputMode::Secret
        );
        let normalized = if single {
            text.replace(['\n', '\r'], " ")
        } else {
            text.replace("\r\n", "\n").replace('\r', "\n")
        };
        self.update_text(range, &normalized, true, window, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.range_from_utf16(range))
            .or(self.marked.take())
            .unwrap_or(self.selection.clone());
        let start = range.start;
        self.marked = (!text.is_empty()).then_some(start..start + text.len());
        self.update_text(range, text, false, window, cx);
        if let Some(selected) = selected {
            self.selection = start + byte_for_unit(text, selected.start, true)
                ..start + byte_for_unit(text, selected.end, true);
        }
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let geometry = self.geometry.as_ref()?;
        let range = self.range_from_utf16(range);
        let start = geometry.position(range.start)?;
        let end = geometry.position(range.end)?;
        Some(Bounds::from_corners(
            start,
            point(end.x.max(start.x + px(1.)), end.y + geometry.line_height),
        ))
    }
    fn character_index_for_point(
        &mut self,
        pos: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.byte_to_utf16(self.geometry.as_ref()?.index(pos, self.value.len())))
    }
    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selection = self.range_from_utf16(range);
        self.reversed = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }
}

impl Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut element = div()
            .id("native-text-input")
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .key_context(match self.mode {
                InputMode::Composer => "KraivenText KraivenComposer",
                InputMode::Picker => "KraivenText KraivenPicker",
                _ => "KraivenText",
            })
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .when(self.mode != InputMode::ReadOnly, |element| {
                element
                    .role(
                        if matches!(
                            self.mode,
                            InputMode::Composer | InputMode::Editor | InputMode::Multiline
                        ) {
                            gpui::accesskit::Role::MultilineTextInput
                        } else {
                            gpui::accesskit::Role::TextInput
                        },
                    )
                    .aria_label(if self.label.is_empty() {
                        self.placeholder.clone()
                    } else {
                        self.label.clone()
                    })
            })
            .on_action(cx.listener(Self::key_backspace))
            .on_action(cx.listener(Self::key_delete))
            .on_action(cx.listener(Self::key_left))
            .on_action(cx.listener(Self::key_right))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::keyboard_return))
            .on_action(cx.listener(|this, _: &Steer, _, cx| {
                if this.marked.is_none() {
                    cx.emit(InputEvent::Steer);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(|this, _: &Cut, window, cx| {
                this.copy(&Copy, window, cx);
                if this.mode != InputMode::Secret {
                    this.insert("", window, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &SelectLeft, _, cx| this.select(this.previous(), true, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectRight, _, cx| this.select(this.next(), true, cx)),
            )
            .on_action(cx.listener(|this, _: &WordLeft, _, cx| {
                let caret = this.caret();
                let index = this.value[..caret]
                    .unicode_word_indices()
                    .last()
                    .map_or(0, |(index, _)| index);
                this.select(index, false, cx);
            }))
            .on_action(cx.listener(|this, _: &WordRight, _, cx| {
                let caret = this.caret();
                let index = this.value[caret..]
                    .unicode_word_indices()
                    .next()
                    .map_or(this.value.len(), |(index, word)| caret + index + word.len());
                this.select(index, false, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                this.select(0, false, cx);
                this.select(this.value.len(), true, cx);
            }))
            .on_action(cx.listener(|this, _: &Home, _, cx| {
                this.select(line_start(&this.value, this.caret()), false, cx)
            }))
            .on_action(cx.listener(|this, _: &End, _, cx| {
                this.select(line_end(&this.value, this.caret()), false, cx)
            }))
            .on_action(cx.listener(|this, _: &DocumentStart, _, cx| this.select(0, false, cx)))
            .on_action(
                cx.listener(|this, _: &DocumentEnd, _, cx| {
                    this.select(this.value.len(), false, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &Up, _, cx| {
                if matches!(this.mode, InputMode::Composer | InputMode::Picker) {
                    cx.emit(InputEvent::Previous);
                } else {
                    this.move_vertical(-1, false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Down, _, cx| {
                if matches!(this.mode, InputMode::Composer | InputMode::Picker) {
                    cx.emit(InputEvent::Next);
                } else {
                    this.move_vertical(1, false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SelectUp, _, cx| this.move_vertical(-1, true, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, _, cx| this.move_vertical(1, true, cx)))
            .on_action(cx.listener(|this, _: &NewLine, window, cx| {
                if matches!(
                    this.mode,
                    InputMode::Editor | InputMode::Composer | InputMode::Multiline
                ) && this.marked.is_none()
                {
                    this.insert("\n", window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &Complete, _, cx| {
                if this.marked.is_none() && this.completion {
                    cx.emit(InputEvent::Complete);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| {
                if this.marked.is_none() && (this.dismissal || this.mode == InputMode::Picker) {
                    cx.emit(InputEvent::Dismiss);
                } else {
                    cx.propagate();
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.selecting = false),
            )
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                if !matches!(
                    this.mode,
                    InputMode::Editor | InputMode::Composer | InputMode::Multiline
                ) {
                    return;
                }
                let Some(geometry) = &this.geometry else {
                    return;
                };
                let delta = event.delta.pixel_delta(geometry.line_height);
                let limit_y = (geometry.extent.height - geometry.bounds.size.height).max(px(0.));
                let limit_x = (geometry.extent.width - geometry.bounds.size.width).max(px(0.));
                if limit_y <= px(0.) && limit_x <= px(0.) {
                    return;
                }
                this.offset.y = (this.offset.y - delta.y).clamp(px(0.), limit_y);
                this.offset.x = (this.offset.x - delta.x).clamp(px(0.), limit_x);
                cx.stop_propagation();
                cx.notify();
            }));
        if self.mode == InputMode::Editor {
            element = element
                .flex_1()
                .min_h_0()
                .font_family(MONO)
                .text_size(px(13.));
        }
        element.child(InputText { input: cx.entity() })
    }
}

struct Row {
    layout: WrappedLine,
    begin: usize,
    end: usize,
    top: Pixels,
    number: Option<ShapedLine>,
}

struct Geometry {
    rows: Vec<Row>,
    bounds: Bounds<Pixels>,
    extent: Size<Pixels>,
    origin: Point<Pixels>,
    line_height: Pixels,
    secret_offsets: Vec<usize>,
}

impl Geometry {
    fn position(&self, index: usize) -> Option<Point<Pixels>> {
        let row = self
            .rows
            .iter()
            .find(|row| row.begin <= index && index <= row.end)?;
        let index = index - row.begin;
        let index = if self.secret_offsets.is_empty() {
            index
        } else {
            self.secret_offsets
                .partition_point(|offset| *offset < index)
                * '•'.len_utf8()
        };
        let local = row
            .layout
            .position_for_index(index, self.line_height)
            .unwrap_or(point(px(0.), px(0.)));
        Some(point(
            self.origin.x + local.x,
            self.origin.y + row.top + local.y,
        ))
    }

    fn index(&self, location: Point<Pixels>, max: usize) -> usize {
        let y = location.y - self.origin.y;
        let Some(row) = self
            .rows
            .iter()
            .find(|row| y < row.top + row.layout.size(self.line_height).height)
        else {
            return max;
        };
        let local = point(location.x - self.origin.x, (y - row.top).max(px(0.)));
        let index = match row
            .layout
            .closest_index_for_position(local, self.line_height)
        {
            Ok(index) | Err(index) => index,
        };
        let index = if self.secret_offsets.is_empty() {
            index
        } else {
            self.secret_offsets
                .get(index / '•'.len_utf8())
                .copied()
                .unwrap_or(max)
        };
        (row.begin + index).min(row.end).min(max)
    }
}

struct InputText {
    input: Entity<TextInput>,
}

fn shape(input: &TextInput, width: Pixels, window: &mut Window) -> Vec<WrappedLine> {
    let style = window.text_style();
    let empty = input.value.is_empty();
    let content: SharedString = if empty && input.mode != InputMode::Editor {
        input.placeholder.clone()
    } else if input.mode == InputMode::Secret {
        "•".repeat(input.value.chars().count()).into()
    } else {
        input.value.clone().into()
    };
    let run = TextRun {
        len: content.len(),
        font: style.font(),
        color: if empty {
            rgb(MUTED).into()
        } else {
            style.color
        },
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let runs = if let Some(marked) = &input.marked
        && input.mode != InputMode::Secret
    {
        vec![
            TextRun {
                len: marked.start,
                ..run.clone()
            },
            TextRun {
                len: marked.len(),
                underline: Some(UnderlineStyle {
                    color: Some(run.color),
                    thickness: px(1.),
                    wavy: false,
                }),
                ..run.clone()
            },
            TextRun {
                len: content.len().saturating_sub(marked.end),
                ..run
            },
        ]
    } else if !input.highlights.is_empty() && !empty {
        let mut runs = Vec::new();
        let mut end = 0;
        for (range, highlight) in &input.highlights {
            if range.start < end || range.end > content.len() {
                continue;
            }
            if range.start > end {
                runs.push(TextRun {
                    len: range.start - end,
                    ..run.clone()
                });
            }
            let decorated = style.clone().highlight(highlight.clone());
            runs.push(TextRun {
                len: range.len(),
                font: decorated.font(),
                color: decorated.color,
                background_color: decorated.background_color,
                underline: decorated.underline,
                strikethrough: decorated.strikethrough,
            });
            end = range.end;
        }
        if end < content.len() {
            runs.push(TextRun {
                len: content.len() - end,
                ..run
            });
        }
        runs
    } else {
        vec![run]
    };
    let wrap = matches!(
        input.mode,
        InputMode::Composer | InputMode::Multiline | InputMode::ReadOnly
    )
    .then_some(width.max(px(1.)));
    window
        .text_system()
        .shape_text(
            content,
            style.font_size.to_pixels(window.rem_size()),
            &runs,
            wrap,
            None,
        )
        .map(|lines| lines.into_iter().collect())
        .unwrap_or_default()
}

impl Element for InputText {
    type RequestLayoutState = ();
    type PrepaintState = Rc<Geometry>;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mode = self.input.read(cx).mode;
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        if mode == InputMode::Editor {
            style.flex_grow = 1.;
            style.min_size.height = px(0.).into();
            return (window.request_layout(style, [], cx), ());
        }
        let input = self.input.clone();
        let id = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.unwrap_or_else(|| match available.width {
                AvailableSpace::Definite(width) => width,
                _ => px(340.),
            });
            let view = input.read(cx);
            let line_height = window.line_height();
            let height = shape(view, width, window)
                .iter()
                .map(|line| line.size(line_height).height)
                .sum::<Pixels>();
            let height = match mode {
                InputMode::Composer | InputMode::Multiline => height
                    .max(px(51.))
                    .min((window.viewport_size().height / 4.).max(px(51.))),
                InputMode::ReadOnly => height.max(line_height),
                _ => line_height.max(px(22.)),
            };
            size(width, height)
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let line_height = window.line_height();
        let gutter = if input.mode == InputMode::Editor {
            px(51.)
        } else {
            px(0.)
        };
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let mut offset = input.offset;
        let mut top = px(0.);
        let mut width = px(0.);
        let mut rows = Vec::new();
        if input.mode == InputMode::Editor {
            top = line_height * input.line_starts.len();
            if input.reveal_caret {
                let caret_line = input
                    .line_starts
                    .partition_point(|start| *start <= input.caret())
                    .saturating_sub(1);
                let caret_y = line_height * caret_line;
                offset.y = offset.y.clamp(
                    (caret_y + line_height - bounds.size.height)
                        .max(px(0.))
                        .min(caret_y),
                    caret_y,
                );
            }
            offset.y = offset.y.min((top - bounds.size.height).max(px(0.)));
            let first = ((offset.y / line_height) as usize).saturating_sub(2);
            let visible = ((bounds.size.height / line_height) as usize).saturating_add(5);
            let last = (first + visible).min(input.line_starts.len());
            width = input.editor_width;
            for index in first..last {
                let begin = input.line_starts[index];
                let end = input
                    .line_starts
                    .get(index + 1)
                    .map_or(input.value.len(), |next| next - 1);
                let text = &input.value[begin..end];
                let run = TextRun {
                    len: text.len(),
                    font: style.font(),
                    color: style.color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let layout = window
                    .text_system()
                    .shape_text(text.to_owned().into(), font_size, &[run], None, None)
                    .ok()
                    .and_then(|mut layouts| layouts.pop())
                    .unwrap_or_default();
                let label = (index + 1).to_string();
                let run = TextRun {
                    len: label.len(),
                    font: style.font(),
                    color: rgb(MUTED).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let number = Some(window.text_system().shape_line(
                    label.into(),
                    font_size,
                    &[run],
                    None,
                ));
                width = width.max(layout.width());
                rows.push(Row {
                    layout,
                    begin,
                    end,
                    top: line_height * index,
                    number,
                });
            }
        } else {
            let mut begin = 0;
            for layout in shape(input, bounds.size.width, window) {
                let len = if input.value.is_empty() {
                    0
                } else if input.mode == InputMode::Secret {
                    input.value.len()
                } else {
                    layout.len()
                };
                let end = (begin + len).min(input.value.len());
                let dimensions = layout.size(line_height);
                rows.push(Row {
                    layout,
                    begin,
                    end,
                    top,
                    number: None,
                });
                begin = end + 1;
                top += dimensions.height;
                width = width.max(dimensions.width);
            }
        }
        let secret_offsets = if input.mode == InputMode::Secret {
            input
                .value
                .char_indices()
                .map(|(index, _)| index)
                .chain([input.value.len()])
                .collect()
        } else {
            Vec::new()
        };
        let mut geometry = Geometry {
            rows,
            bounds,
            extent: size(width + gutter, top),
            origin: bounds.origin + point(gutter - offset.x, -offset.y),
            line_height,
            secret_offsets,
        };
        if input.reveal_caret
            && let Some(caret) = geometry.position(input.caret())
        {
            offset.x += (caret.x - bounds.right() + px(2.)).max(px(0.))
                + (caret.x - bounds.left() - gutter).min(px(0.));
            offset.y += (caret.y + line_height - bounds.bottom()).max(px(0.))
                + (caret.y - bounds.top()).min(px(0.));
        }
        offset.x = offset.x.clamp(
            px(0.),
            (geometry.extent.width - bounds.size.width + px(3.)).max(px(0.)),
        );
        offset.y = offset.y.clamp(
            px(0.),
            (geometry.extent.height - bounds.size.height).max(px(0.)),
        );
        geometry.origin = bounds.origin + point(gutter - offset.x, -offset.y);
        self.input.update(cx, |input, _| {
            input.offset = offset;
            input.reveal_caret = false;
            input.editor_width = width;
        });
        Rc::new(geometry)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        geometry: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let input = self.input.read(cx);
        let focus = input.focus.clone();
        let selection = input.selection.clone();
        let caret = input.caret();
        let mode = input.mode;
        let focused = focus.is_focused(window);
        if mode != InputMode::ReadOnly {
            window.handle_input(
                &focus,
                ElementInputHandler::new(bounds, self.input.clone()),
                cx,
            );
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let gutter = if mode == InputMode::Editor {
                px(51.)
            } else {
                px(0.)
            };
            let text_bounds = Bounds::new(
                bounds.origin + point(gutter, px(0.)),
                size((bounds.size.width - gutter).max(px(0.)), bounds.size.height),
            );
            window.with_content_mask(
                Some(ContentMask {
                    bounds: text_bounds,
                }),
                |window| {
                    for row in &geometry.rows {
                        let origin = geometry.origin + point(px(0.), row.top);
                        let height = row.layout.size(geometry.line_height).height;
                        if origin.y + height < bounds.top() {
                            continue;
                        }
                        if origin.y > bounds.bottom() {
                            break;
                        }
                        if !selection.is_empty()
                            && selection.start <= row.end
                            && selection.end > row.begin
                            && mode != InputMode::Secret
                        {
                            let start = selection.start.saturating_sub(row.begin);
                            let end = selection.end.min(row.end) - row.begin;
                            if let (Some(a), Some(b)) = (
                                row.layout.position_for_index(start, geometry.line_height),
                                row.layout.position_for_index(end, geometry.line_height),
                            ) {
                                let mut y = a.y;
                                while y <= b.y {
                                    let left = if y == a.y { a.x } else { px(0.) };
                                    let right = if y == b.y {
                                        b.x.max(left + px(3.))
                                    } else {
                                        text_bounds.size.width
                                    };
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            origin + point(left, y),
                                            size(right - left, geometry.line_height),
                                        ),
                                        rgba(0x74d3aa50),
                                    ));
                                    y += geometry.line_height;
                                }
                            }
                        }
                        let _ = row.layout.paint_background(
                            origin,
                            geometry.line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                        let _ = row.layout.paint(
                            origin,
                            geometry.line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    }
                    if focused
                        && mode != InputMode::ReadOnly
                        && selection.is_empty()
                        && let Some(position) = geometry.position(caret)
                    {
                        window.paint_quad(fill(
                            Bounds::new(
                                position + point(px(0.), px(2.)),
                                size(px(1.), geometry.line_height - px(3.)),
                            ),
                            rgb(ACCENT),
                        ));
                    }
                },
            );
            if mode == InputMode::Editor {
                for row in &geometry.rows {
                    if let Some(number) = &row.number {
                        let origin = point(
                            bounds.left() + gutter - number.width - px(18.),
                            geometry.origin.y + row.top,
                        );
                        let _ = number.paint(
                            origin,
                            geometry.line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    }
                }
            }
        });
        self.input
            .update(cx, |input, _| input.geometry = Some(geometry.clone()));
    }
}
