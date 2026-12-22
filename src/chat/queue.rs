use gpui::{prelude::*, *};
use uuid::Uuid;

use super::{
    Conversation, Operation, SendTarget,
    composer::mentioned_skills,
    images::{self, Attachment, ImageInput},
    input::{InputEvent, InputMode, TextInput},
    thread::{StopState, Thread},
};
use crate::ui::*;
use kraiven_core::codex::SkillMention;

pub(super) struct QueueEdit {
    message_id: Uuid,
    input: Entity<TextInput>,
    attachments: Vec<Attachment>,
    reading_images: bool,
    error: Option<String>,
    _subscription: Subscription,
}

impl QueueEdit {
    fn has_content(&self, cx: &App) -> bool {
        !self.input.read(cx).value().trim().is_empty() || !self.attachments.is_empty()
    }

    pub(super) fn is_composing(&self, window: &Window, cx: &App) -> bool {
        self.input.focus_handle(cx).is_focused(window) && self.input.read(cx).is_composing()
    }
}

impl Conversation {
    fn queue_edit_mut(&mut self, chat_id: &str, editor: EntityId) -> Option<&mut QueueEdit> {
        self.threads
            .get_mut(chat_id)?
            .queue_edit
            .as_mut()
            .filter(|edit| edit.input.entity_id() == editor)
    }

    fn edit_follow_up(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat_id) = self.chat.clone() else {
            return;
        };
        let Some(thread) = self.threads.get_mut(&chat_id) else {
            return;
        };
        if thread.queue_edit.is_some() || thread.sending_follow_up == Some(id) {
            return;
        }
        let Some(index) = thread.follow_up_index(id) else {
            return;
        };
        let message = &thread.follow_ups[index];
        let input = cx.new(|cx| {
            let mut input = TextInput::new(InputMode::Composer, "Edit queued message…", cx);
            input.set_label("Edit queued message", cx);
            input.set_value(message.text.clone(), cx);
            input.set_suggestions(false, true);
            input
        });
        let attachments = message.attachments.clone();
        let subscription =
            cx.subscribe_in(&input, window, move |this, input, event, window, cx| {
                let editor = input.entity_id();
                if this.chat.as_deref() != Some(&chat_id) {
                    return;
                }
                match event {
                    InputEvent::Changed => cx.notify(),
                    InputEvent::Submit => this.finish_queue_edit(true, window, cx),
                    InputEvent::Dismiss => this.finish_queue_edit(false, window, cx),
                    InputEvent::PasteImages(images) => this.add_queue_images(
                        &chat_id,
                        editor,
                        images.iter().cloned().map(ImageInput::Clipboard).collect(),
                        cx,
                    ),
                    InputEvent::Previous | InputEvent::Next => {
                        let direction = if matches!(event, InputEvent::Previous) {
                            -1
                        } else {
                            1
                        };
                        input.update(cx, |input, cx| input.move_vertical(direction, false, cx));
                    }
                    _ => {}
                }
            });
        window.focus(&input.focus_handle(cx), cx);
        thread.queue_edit = Some(QueueEdit {
            message_id: id,
            input,
            attachments,
            reading_images: false,
            error: None,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn finish_queue_edit(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.chat.clone() else {
            return;
        };
        let Some(thread) = self.threads.get_mut(&id) else {
            return;
        };
        let Some(edit) = &thread.queue_edit else {
            return;
        };
        if save && (edit.reading_images || !edit.has_content(cx)) {
            return;
        }
        let edit = thread.queue_edit.take().unwrap();
        if save && let Some(index) = thread.follow_up_index(edit.message_id) {
            let message = &mut thread.follow_ups[index];
            message.text = edit.input.read(cx).value().to_owned();
            message.attachments = edit.attachments;
            message.skills = mentioned_skills(&message.text)
                .into_iter()
                .map(|name| SkillMention {
                    path: message
                        .skills
                        .iter()
                        .find(|skill| skill.name == name)
                        .and_then(|skill| skill.path.clone()),
                    name,
                })
                .collect();
        }
        self.focus(window, cx);
        self.dispatch_follow_up(&id, cx);
        cx.notify();
    }

    fn choose_queue_images(&mut self, cx: &mut Context<Self>) {
        let Some(chat_id) = self.chat.clone() else {
            return;
        };
        let Some(edit) = self.thread().and_then(|thread| thread.queue_edit.as_ref()) else {
            return;
        };
        let editor = edit.input.entity_id();
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach images".into()),
        });
        cx.spawn(async move |entity, cx| {
            let result = chosen.await;
            let _ = entity.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) => this.add_queue_images(
                    &chat_id,
                    editor,
                    paths.into_iter().map(ImageInput::Path).collect(),
                    cx,
                ),
                Ok(Err(error)) => {
                    if let Some(edit) = this.queue_edit_mut(&chat_id, editor) {
                        edit.error = Some(error.to_string());
                        cx.notify();
                    }
                }
                _ => {}
            });
        })
        .detach();
    }

    fn add_queue_images(
        &mut self,
        chat_id: &str,
        editor: EntityId,
        inputs: Vec<ImageInput>,
        cx: &mut Context<Self>,
    ) {
        let supports_images = self.chat.as_deref() != Some(chat_id) || self.permits_images();
        let Some(edit) = self.queue_edit_mut(chat_id, editor) else {
            return;
        };
        if !supports_images {
            edit.error = Some("Select a model that supports images.".into());
            cx.notify();
            return;
        }
        if edit.reading_images || inputs.is_empty() {
            return;
        }
        edit.reading_images = true;
        edit.error = None;
        let count = edit.attachments.len();
        let size = edit
            .attachments
            .iter()
            .map(|item| item.image.bytes.len())
            .sum();
        let chat_id = chat_id.to_owned();
        cx.spawn(async move |entity, cx| {
            let (images, error) = cx
                .background_executor()
                .spawn(async move { images::attachments(inputs, count, size) })
                .await;
            let _ = entity.update(cx, |this, cx| {
                if let Some(edit) = this.queue_edit_mut(&chat_id, editor) {
                    edit.attachments.extend(images);
                    edit.error = error;
                    edit.reading_images = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn can_send_follow_up_now(&self, thread: &Thread) -> bool {
        self.is_online()
            && !self.archived()
            && !self.is_pending()
            && thread.queued.is_none()
            && thread.stop == StopState::Idle
    }

    fn send_follow_up_now(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(chat_id) = self.chat.clone() else {
            return;
        };
        let Some(thread) = self
            .thread()
            .filter(|thread| self.can_send_follow_up_now(thread))
        else {
            return;
        };
        let Some(index) = thread.follow_up_index(id) else {
            return;
        };
        let message = thread.follow_ups[index].clone();
        if !message.attachments.is_empty() && !self.permits_images() {
            self.report("Select a model that supports images.".into(), cx);
            return;
        }
        let target = SendTarget::QueuedNow(thread.active.clone());
        self.error = None;
        self.start_operation(chat_id, Operation::Send { message, target }, cx);
    }

    fn toggle_queue_pause(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.chat.clone() else {
            return;
        };
        let can_resume = self.is_online() && !self.archived() && !self.is_pending();
        if let Some(thread) = self.threads.get_mut(&id)
            && !thread.follow_ups.is_empty()
            && (!thread.queue_paused || can_resume)
        {
            thread.queue_paused = !thread.queue_paused;
            self.dispatch_follow_up(&id, cx);
            cx.notify();
        }
    }

    pub(super) fn render_queue(&self, thread: &Thread, cx: &mut Context<Self>) -> impl IntoElement {
        let archived = self.archived();
        let label = if thread.queue_paused {
            "Queue paused"
        } else if thread.queue_edit.is_some() {
            "Queue paused while editing"
        } else {
            "Queued messages"
        };
        let toggle = if thread.queue_paused {
            "Resume queue"
        } else {
            "Pause queue"
        };
        div()
            .id("chat-queue-list")
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(9.))
            .rounded(px(9.))
            .border_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_color(rgb(MUTED))
                    .child(label)
                    .children(
                        (!archived
                            && (!thread.queue_paused || (self.is_online() && !self.is_pending())))
                        .then(|| {
                            button("toggle-chat-queue", toggle, toggle)
                                .h(px(26.))
                                .text_color(rgb(ACCENT))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_queue_pause(cx)))
                        }),
                    ),
            )
            .children(
                thread
                    .follow_ups
                    .iter()
                    .enumerate()
                    .map(|(index, message)| {
                        let row = div()
                            .id(SharedString::from(message.id.to_string()))
                            .border_t_1()
                            .border_color(rgb(LINE))
                            .pt(px(4.));
                        if let Some(edit) = thread
                            .queue_edit
                            .as_ref()
                            .filter(|edit| edit.message_id == message.id)
                        {
                            return row.child(self.render_queue_editor(edit, cx));
                        }
                        let attachment_count = message.attachments.len();
                        let text = if message.text.trim().is_empty() {
                            format!(
                                "{attachment_count} attached {}",
                                if attachment_count == 1 {
                                    "image"
                                } else {
                                    "images"
                                }
                            )
                        } else {
                            message
                                .text
                                .trim()
                                .lines()
                                .next()
                                .unwrap_or_default()
                                .to_owned()
                        };
                        row.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .children(
                                    (attachment_count > 0).then(|| icon("paperclip", 13., MUTED)),
                                )
                                .child(div().flex_1().min_w_0().truncate().child(text))
                                .child(self.render_queue_actions(thread, index, cx)),
                        )
                    }),
            )
    }

    fn render_queue_actions(&self, thread: &Thread, index: usize, cx: &mut Context<Self>) -> Div {
        let id = thread.follow_ups[index].id;
        let mut actions = div().flex().flex_none().items_center().gap(px(2.));
        if thread.sending_follow_up == Some(id) {
            return actions.child(div().text_color(rgb(MUTED)).child("Sending…"));
        }
        if self.archived() {
            return actions;
        }
        for (offset, action, text, rotation) in [
            (-1, "move-up", "Move message up", 0.),
            (1, "move-down", "Move message down", std::f32::consts::PI),
        ] {
            let neighbor = index
                .checked_add_signed(offset)
                .and_then(|target| thread.follow_ups.get(target));
            if neighbor.is_some_and(|target| thread.sending_follow_up != Some(target.id)) {
                actions = actions.child(
                    button(
                        action,
                        text,
                        icon("arrow-up", 14., MUTED)
                            .with_transformation(Transformation::rotate(Radians(rotation))),
                    )
                    .size(px(25.))
                    .px_0()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(thread) = this
                            .chat
                            .as_ref()
                            .and_then(|chat_id| this.threads.get_mut(chat_id))
                        {
                            thread.move_follow_up(id, offset);
                            cx.notify();
                        }
                    })),
                );
            }
        }
        if thread.queue_edit.is_none() {
            actions = actions.child(
                icon_button("edit", "Edit queued message", "pencil", MUTED)
                    .size(px(25.))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.edit_follow_up(id, window, cx)),
                    ),
            );
        }
        actions = actions.child(
            icon_button("delete", "Remove queued message", "trash2", MUTED)
                .size(px(25.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(thread) = this
                        .chat
                        .as_ref()
                        .and_then(|chat_id| this.threads.get_mut(chat_id))
                        && thread.sending_follow_up != Some(id)
                    {
                        thread.remove_follow_up(id);
                        cx.notify();
                    }
                })),
        );
        if self.can_send_follow_up_now(thread) {
            let (label, description) = if thread.active.is_some() {
                ("Steer", "Steer with queued message")
            } else {
                ("Send now", "Send queued message now")
            };
            actions = actions.child(
                button("send-now", description, label)
                    .h(px(25.))
                    .text_color(rgb(ACCENT))
                    .on_click(cx.listener(move |this, _, _, cx| this.send_follow_up_now(id, cx))),
            );
        }
        actions
    }

    fn render_queue_editor(&self, edit: &QueueEdit, cx: &mut Context<Self>) -> impl IntoElement {
        let save = button("save-edit", "Save changes to queued message", "Save")
            .h(px(25.))
            .text_color(rgb(ACCENT));
        let can_save = edit.has_content(cx) && !edit.reading_images;
        let editor = edit.input.entity_id();
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .px(px(7.))
                    .py(px(4.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(CHROME))
                    .child(edit.input.clone()),
            )
            .children(edit.attachments.iter().map(|attachment| {
                let attachment_id = attachment.id.clone();
                div()
                    .id(SharedString::from(attachment.id.clone()))
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(5.))
                    .child(icon("paperclip", 13., MUTED))
                    .child(div().flex_1().truncate().child(attachment.name.clone()))
                    .child(
                        icon_button("remove-image", "Remove attached image", "x", MUTED)
                            .size(px(23.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let Some(chat_id) = this.chat.clone() else {
                                    return;
                                };
                                if let Some(edit) = this.queue_edit_mut(&chat_id, editor) {
                                    edit.attachments
                                        .retain(|attachment| attachment.id != attachment_id);
                                    cx.notify();
                                }
                            })),
                    )
            }))
            .children(
                edit.error
                    .clone()
                    .map(|error| div().text_color(rgb(ERROR)).child(error)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .children((self.permits_images() && !edit.reading_images).then(|| {
                        icon_button("attach-images", "Attach images", "paperclip", MUTED)
                            .size(px(25.))
                            .on_click(cx.listener(|this, _, _, cx| this.choose_queue_images(cx)))
                    }))
                    .children(
                        edit.reading_images
                            .then(|| div().text_color(rgb(MUTED)).child("Reading images…")),
                    )
                    .child(div().flex_1())
                    .child(
                        button("cancel-edit", "Cancel editing queued message", "Cancel")
                            .h(px(25.))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish_queue_edit(false, window, cx)
                            })),
                    )
                    .child(if can_save {
                        save.on_click(cx.listener(|this, _, window, cx| {
                            this.finish_queue_edit(true, window, cx)
                        }))
                    } else {
                        save.opacity(0.52).tab_stop(false)
                    }),
            )
    }
}
