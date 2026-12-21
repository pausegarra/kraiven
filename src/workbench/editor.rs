use std::sync::Arc;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding, PromptButton,
    PromptLevel, Role, SharedString, Subscription, Window, actions, div, prelude::*, px, rgb,
};
use kraiven_core::{AppState, files::ReadFile};

use super::{FilePosition, work_button};
use crate::{
    chat::input::{InputEvent, InputMode, TextInput},
    ui::{ERROR, LINE, MONO, MUTED, WARN, icon},
};

actions!(workbench, [SaveFile]);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("cmd-s", SaveFile, Some("FileEditor"))]);
}

pub(super) enum EditorEvent {
    DirtyChanged,
    Saved,
}

impl EventEmitter<EditorEvent> for Editor {}

pub(super) struct Editor {
    state: Arc<AppState>,
    scope: Option<String>,
    path: String,
    input: Entity<TextInput>,
    original: String,
    original_display: String,
    crlf: bool,
    dirty: bool,
    saving: bool,
    reloading: bool,
    error: Option<String>,
    _input_changes: Subscription,
}

fn display_text(original: &str) -> (String, bool) {
    let crlf = original.contains("\r\n")
        && original.bytes().enumerate().all(|(index, byte)| {
            byte != b'\n' || original.as_bytes().get(index.wrapping_sub(1)) == Some(&b'\r')
        });
    (original.replace("\r\n", "\n"), crlf)
}

impl Editor {
    pub(super) fn new(
        state: Arc<AppState>,
        scope: Option<String>,
        path: String,
        original: String,
        position: Option<FilePosition>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (original_display, crlf) = display_text(&original);
        let input = cx.new(|cx| {
            let mut input = TextInput::new(InputMode::Editor, "", cx);
            input.set_label(format!("Edit {path}"), cx);
            input.set_value(original_display.clone(), cx);
            input.set_caret(0, cx);
            input
        });
        let sub = cx.subscribe(&input, |this, _, event, cx| {
            if matches!(event, InputEvent::Changed) {
                this.update_dirty(cx);
                cx.notify();
            }
        });
        let mut editor = Self {
            state,
            scope,
            path,
            input,
            original,
            original_display,
            crlf,
            dirty: false,
            saving: false,
            reloading: false,
            error: None,
            _input_changes: sub,
        };
        if let Some(position) = position {
            editor.go_to(position, cx);
        }
        editor
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.input.read(cx).value() != self.original_display
    }

    pub(super) fn busy(&self) -> bool {
        self.saving || self.reloading
    }

    fn update_dirty(&mut self, cx: &mut Context<Self>) {
        let dirty = self.dirty(cx);
        if dirty != self.dirty {
            self.dirty = dirty;
            cx.emit(EditorEvent::DirtyChanged);
        }
    }

    pub(super) fn go_to(&mut self, position: FilePosition, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            let content = input.value();
            let mut lines = content.split('\n').peekable();
            let mut start = 0;
            let mut line = lines.next().unwrap_or("");
            for _ in 1..position.line {
                let Some(next) = lines.next() else {
                    break;
                };
                start += line.len() + 1;
                line = next;
            }
            let column = position.column.saturating_sub(1);
            let last = line
                .char_indices()
                .nth(column)
                .map(|(index, _)| index)
                .unwrap_or(line.len());
            input.set_caret(start + last, cx);
        });
    }

    fn save(&mut self, _: &SaveFile, _: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.dirty(cx) {
            return;
        }
        let display = self.input.read(cx).value().to_owned();
        let content = if self.crlf {
            display.replace('\n', "\r\n")
        } else {
            display.clone()
        };
        self.saving = true;
        self.error = None;
        cx.notify();
        let state = self.state.clone();
        let scope = self.scope.clone();
        let path = self.path.clone();
        let original = self.original.clone();
        cx.spawn(async move |this, cx| {
            let result =
                kraiven_core::save_file(&state, scope, path, original, content.clone()).await;
            this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(()) => {
                        this.original = content;
                        this.original_display = display;
                        this.update_dirty(cx);
                        cx.emit(EditorEvent::Saved);
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let prompt = self.dirty(cx).then(|| {
            window.prompt(
                PromptLevel::Warning,
                "Unsaved changes",
                Some("Discard your edits and reload the file?"),
                &[
                    PromptButton::ok("Discard and Reload"),
                    PromptButton::cancel("Cancel"),
                ],
                cx,
            )
        });
        let state = self.state.clone();
        let scope = self.scope.clone();
        let path = self.path.clone();
        self.reloading = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            if let Some(prompt) = prompt
                && prompt.await != Ok(0)
            {
                this.update(cx, |this, cx| {
                    this.reloading = false;
                    cx.notify();
                })
                .ok();
                return;
            }
            let before = this
                .update(cx, |this, cx| this.input.read(cx).value().to_owned())
                .ok();
            let Some(before) = before else {
                return;
            };
            let result = kraiven_core::read_file(&state, scope, path).await;
            this.update(cx, |this, cx| {
                this.reloading = false;
                match result {
                    Ok(ReadFile::Text { content }) if this.input.read(cx).value() == before => {
                        let (display, crlf) = display_text(&content);
                        this.original = content;
                        this.original_display = display.clone();
                        this.crlf = crlf;
                        this.input
                            .update(cx, |input, cx| input.set_value(display, cx));
                        this.update_dirty(cx);
                    }
                    Ok(ReadFile::Text { .. }) => this.error = Some(
                        "The draft changed while reloading. Reload again to discard your edits."
                            .into(),
                    ),
                    Ok(ReadFile::Unsupported { message }) => this.error = Some(message.to_string()),
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lines = self
            .input
            .read(cx)
            .value()
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count()
            + 1;
        let dirty = self.dirty(cx);
        div()
            .id("file-editor")
            .role(Role::Region)
            .aria_label(SharedString::from(format!("Edit {}", self.path)))
            .key_context("FileEditor")
            .on_action(cx.listener(Self::save))
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .px(px(10.))
                    .py(px(6.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_color(rgb(MUTED))
                            .child(icon("file-code2", 16., MUTED))
                            .child(div().min_w_0().text_ellipsis().child(self.path.clone())),
                    )
                    .child(
                        work_button("reload-file", "Reload file")
                            .h(px(30.))
                            .child(icon("rotate-cw", 15., MUTED))
                            .when(self.busy(), |button| button.opacity(0.53))
                            .on_click(cx.listener(|this, _, window, cx| this.reload(window, cx))),
                    ),
            )
            .when_some(self.error.clone(), |el, error| {
                el.child(
                    div()
                        .id("editor-error")
                        .role(Role::Alert)
                        .flex_shrink_0()
                        .px(px(10.))
                        .py(px(6.))
                        .text_color(rgb(ERROR))
                        .child(error),
                )
            })
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .relative()
                    .pt(px(10.))
                    .bg(rgb(0x121b19))
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(42.))
                            .bg(rgb(crate::ui::PANEL))
                            .border_r_1()
                            .border_color(rgb(LINE)),
                    )
                    .child(self.input.clone()),
            )
            .child(
                div()
                    .id("editor-status")
                    .role(Role::Status)
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .px(px(10.))
                    .py(px(6.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .text_color(rgb(MUTED))
                    .font_family(MONO)
                    .text_size(px(11.))
                    .child("UTF-8")
                    .child(if self.crlf { "CRLF" } else { "LF" })
                    .child(format!(
                        "{lines} {}",
                        if lines == 1 { "line" } else { "lines" }
                    ))
                    .child(
                        div()
                            .ml_auto()
                            .when(dirty, |el| el.text_color(rgb(WARN)))
                            .child(if self.saving {
                                "Saving…"
                            } else if self.reloading {
                                "Reloading…"
                            } else if dirty {
                                "Unsaved"
                            } else {
                                "Saved"
                            }),
                    ),
            )
    }
}
