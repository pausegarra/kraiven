use std::{
    collections::BTreeMap,
    hash::{Hash, Hasher},
};

use gpui::{prelude::*, *};
use serde_json::{Value, json};

use super::{
    markdown::local_image_path,
    thread::{Turn, error_message, now_ms, user_text},
    *,
};

const LINE_STRONG: u32 = 0x3c5049;
const USER: u32 = 0x202d29;
const INK: u32 = 0x122a22;

impl Conversation {
    pub(super) fn render_timeline(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = window.viewport_size().width <= px(620.);
        let chat = self.chat.clone();
        let thread = chat.as_ref().and_then(|id| self.threads.remove(id));
        let empty = thread.as_ref().is_none_or(|thread| {
            thread.turns.is_empty()
                && thread.queued.is_none()
                && thread.follow_ups.is_empty()
                && thread.approvals.is_empty()
                && !thread.loading
        });
        let mut area = div()
            .id("conversation-timeline")
            .flex_1()
            .min_h_0()
            .w_full()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.timeline)
            .on_scroll(cx.listener(|_, _, window, cx| {
                let entity = cx.weak_entity();
                window.on_next_frame(move |_, cx| {
                    let _ = entity.update(cx, |this, _| {
                        this.follow =
                            this.timeline.max_offset().y - (-this.timeline.offset().y) < px(120.);
                    });
                });
            }));
        if empty {
            let folder = self.folder.as_ref();
            let title = if folder.is_some() {
                if self.chat.is_some() {
                    "Codex chat"
                } else {
                    "New chat"
                }
            } else if self.standalone {
                "Opening workspace…"
            } else {
                "Start a chat"
            };
            let description = if let Some((name, _)) = folder {
                if self.standalone {
                    "Standalone chats share Kraiven’s local working folder.".into()
                } else {
                    format!("Ask Codex to explore, explain, or edit the code in {name}.")
                }
            } else if self.standalone {
                "Opening Kraiven’s standalone working folder.".into()
            } else {
                "Open a project or start a standalone chat with Codex.".into()
            };
            let welcome = div()
                .flex()
                .flex_col()
                .items_center()
                .text_center()
                .max_w(px(430.))
                .px(px(26.))
                .py(px(34.))
                .child(
                    div()
                        .size(px(50.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(12.))
                        .bg(rgb(0x273d35))
                        .border_1()
                        .border_color(rgb(0x3c5a4d))
                        .child(icon("kraiven", 31., ACCENT)),
                )
                .child(
                    div()
                        .mt(px(18.))
                        .text_size(px(28.))
                        .line_height(px(32.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .mt(px(8.))
                        .max_w(px(310.))
                        .text_color(rgb(MUTED))
                        .text_size(px(14.))
                        .line_height(px(22.))
                        .child(description),
                )
                .children((folder.is_none() && !self.standalone).then(|| {
                    div()
                        .mt(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(7.))
                        .flex_wrap()
                        .child(primary("new-standalone", "New standalone chat").on_click(
                            cx.listener(|_, _, _, cx| cx.emit(ConversationEvent::NewStandalone)),
                        ))
                        .child(
                            secondary(
                                "add-chat-project",
                                "Add project",
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .child(icon("folder-plus", 17., TEXT))
                                    .child("Add project"),
                            )
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(ConversationEvent::AddProject)),
                            ),
                        )
                }));
            area = area.flex().items_center().justify_center().child(welcome);
        } else if let Some(thread) = &thread {
            let rewind_blocked = self.archived()
                || self.is_pending()
                || thread.active.is_some()
                || thread.queued.is_some()
                || !thread.approvals.is_empty()
                || !self.is_online();
            let last_missing_checkpoint = thread
                .turns
                .iter()
                .rposition(|turn| turn.data["fileCheckpoint"] != true);
            let mut content = div()
                .id("conversation-history")
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .max_w(px(806.))
                .mx_auto()
                .pt(px(25.))
                .pb(px(24.))
                .px(px(if compact { 13. } else { 24. }))
                .gap(px(24.));
            if thread.loading {
                content = content.child(div().text_color(rgb(MUTED)).child("Loading chat…"));
            }
            for (index, turn) in thread.turns.iter().enumerate() {
                let why = if self.archived() {
                    Some("Restore this chat before rewinding")
                } else if rewind_blocked {
                    Some(if !self.is_online() {
                        "Connect the chat account to rewind"
                    } else {
                        "Wait for the chat to finish before rewinding"
                    })
                } else if last_missing_checkpoint.is_some_and(|last| index <= last) {
                    Some("A turn in this range has no file checkpoint")
                } else {
                    None
                };
                let approvals = thread.approvals.iter().filter(|event| {
                    event["params"]["turnId"]
                        .as_str()
                        .or(thread.active.as_deref())
                        == Some(turn.id())
                });
                content = content.child(self.render_turn(turn, approvals, why, cx));
            }
            for event in thread.approvals.iter().filter(|event| {
                let turn_id = event["params"]["turnId"]
                    .as_str()
                    .or(thread.active.as_deref());
                !thread.turns.iter().any(|turn| Some(turn.id()) == turn_id)
            }) {
                content = content.child(self.render_approval(event, cx));
            }
            if let Some(item) = &thread.queued {
                content = content
                    .child(self.user_message("queued", item, None, None, cx))
                    .child(status_row("loader-circle", "Starting Codex…"));
            }
            if !thread.follow_ups.is_empty() {
                let label = if thread.queue_paused {
                    "Queue paused"
                } else {
                    "Queued messages"
                };
                let resume = (thread.queue_paused
                    && self.is_online()
                    && !self.archived()
                    && !self.is_pending())
                .then(|| {
                    button("resume-chat-queue", "Resume queue", "Resume queue")
                        .h(px(26.))
                        .text_color(rgb(ACCENT))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(id) = this.chat.clone()
                                && let Some(thread) = this.threads.get_mut(&id)
                            {
                                thread.queue_paused = false;
                                this.dispatch_follow_up(&id, cx);
                                cx.notify();
                            }
                        }))
                });
                content = content.child(
                    div()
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
                                .children(resume),
                        )
                        .children(thread.follow_ups.iter().map(|message| {
                            let count = message.attachments.len();
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .children((count > 0).then(|| icon("paperclip", 13., MUTED)))
                                .child(div().truncate().child(if message.text.trim().is_empty() {
                                    format!(
                                        "{count} attached {}",
                                        if count == 1 { "image" } else { "images" }
                                    )
                                } else {
                                    message
                                        .text
                                        .trim()
                                        .lines()
                                        .next()
                                        .unwrap_or_default()
                                        .to_owned()
                                }))
                        })),
                );
            }
            area = area.child(content);
        }
        if let (Some(chat), Some(thread)) = (chat, thread) {
            self.threads.insert(chat, thread);
        }
        area.into_any_element()
    }

    fn render_turn<'a>(
        &mut self,
        turn: &Turn,
        approvals: impl Iterator<Item = &'a Value>,
        rewind_block: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = turn.id();
        let mut content = div()
            .id(SharedString::from(format!("turn-{id}")))
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(12.));
        for (index, item) in turn
            .items
            .iter()
            .filter(|item| item["type"] == "userMessage")
            .enumerate()
        {
            content = content.child(self.user_message(
                &format!("{id}-user-{index}"),
                item,
                Some(id),
                rewind_block,
                cx,
            ));
        }
        if let Some((icon, label)) = turn_time(turn) {
            content = content.child(status_row(icon, label));
        }

        let running = turn.status() == "inProgress";
        let last_agent = turn
            .items
            .iter()
            .rposition(|item| item["type"] == "agentMessage" && !string(&item["text"]).is_empty());
        let final_answer = |(index, item): (usize, &Value)| {
            item["type"] == "agentMessage"
                && !string(&item["text"]).is_empty()
                && (item["phase"] == "final_answer"
                    || (item["phase"].is_null() && Some(index) == last_agent && !running))
        };
        let latest_final = turn
            .items
            .iter()
            .enumerate()
            .rfind(|(index, item)| final_answer((*index, *item)))
            .map(|(index, _)| index);
        let mut group = Vec::new();
        let mut final_items = Vec::new();
        let mut response_images = Vec::new();
        let mut group_index = 0;
        for (index, item) in turn.items.iter().enumerate() {
            let item_type = string(&item["type"]);
            let message = string(&item["text"]);
            if is_tool(item_type) {
                group.push(item);
                continue;
            }
            if item_type == "userMessage"
                || !(matches!(
                    item_type,
                    "agentMessage" | "plan" | "imageGeneration" | "imageView"
                ))
            {
                continue;
            }
            if !group.is_empty() {
                content =
                    content.child(self.tools(&format!("{id}-{group_index}"), &group, running, cx));
                group.clear();
                group_index += 1;
            }
            let key = format!("{id}-{index}");
            match item_type {
                "plan" | "agentMessage" if !message.is_empty() => {
                    if final_answer((index, item)) {
                        final_items.push((key, message));
                    } else {
                        let block = self.render_markdown(&key, message, MUTED, cx);
                        let actions = (item_type == "agentMessage").then(|| {
                            self.message_actions(&key, message, None, None, None, false, cx)
                        });
                        content = content.child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(block)
                                .children(actions),
                        );
                    }
                }
                "imageGeneration" | "imageView" => {
                    let source = item["result"]
                        .as_str()
                        .filter(|value| !value.is_empty())
                        .or_else(|| item["savedPath"].as_str())
                        .or_else(|| item["path"].as_str());
                    let alt =
                        item["revisedPrompt"]
                            .as_str()
                            .unwrap_or(if item_type == "imageView" {
                                "Image viewed by Codex"
                            } else {
                                "Image from Codex"
                            });
                    if let Some(source) = source {
                        if latest_final.is_some_and(|last| index > last) && item_type == "imageView"
                        {
                            response_images.push((key, source, alt));
                        } else {
                            content = content.child(self.image_card(&key, source, alt, false, cx));
                        }
                    } else if item_type == "imageGeneration" && running {
                        content = content.child(status_row("image", "Generating image…"));
                    }
                }
                _ => {}
            }
        }
        if !group.is_empty() {
            content =
                content.child(self.tools(&format!("{id}-{group_index}"), &group, running, cx));
        }
        if !turn.plan.is_empty() {
            content = content.child(self.plan(id, &turn.plan, cx));
        }
        for event in approvals {
            content = content.child(self.render_approval(event, cx));
        }
        let files = changed_files(turn);
        if !files.is_empty() {
            content = content.child(self.changed(id, files, cx));
        }
        if !final_items.is_empty() {
            let mut response = div().flex().flex_col().min_w_0().pt(px(5.)).gap(px(7.));
            let count = final_items.len();
            for (index, (key, message)) in final_items.into_iter().enumerate() {
                let mut block = div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(self.render_markdown(&key, message, TEXT, cx));
                if index + 1 == count {
                    block =
                        block.children(response_images.iter().map(|(key, source, alt)| {
                            self.image_card(key, source, alt, false, cx)
                        }));
                }
                response = response.child(
                    block.child(self.message_actions(&key, message, None, None, None, false, cx)),
                );
            }
            content = content.child(response);
        }
        content.into_any_element()
    }

    fn user_message(
        &mut self,
        id: &str,
        item: &Value,
        turn: Option<&str>,
        rewind_block: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = user_text(item);
        let mut pictures = values(&item["content"])
            .iter()
            .filter(|part| matches!(part["type"].as_str(), Some("image" | "localImage")))
            .filter_map(|part| {
                part["url"]
                    .as_str()
                    .or_else(|| part["path"].as_str())
                    .map(|source| (source, part["name"].as_str()))
            });
        let mut bubble = div()
            .flex()
            .flex_col()
            .min_w_0()
            .rounded(px(10.))
            .bg(rgb(USER))
            .border_1()
            .border_color(rgb(0x344640))
            .px(px(14.))
            .py(px(11.))
            .line_height(px(20.))
            .text_size(px(13.));
        if !text.is_empty() {
            bubble = bubble.child(self.read_only(format!("user-message-{id}"), text.clone(), cx));
        }
        let pictures = pictures
            .by_ref()
            .enumerate()
            .map(|(index, (source, alt))| {
                let name = alt
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Image {}", index + 1));
                self.image_card(&format!("{id}-attachment-{index}"), source, &name, true, cx)
            })
            .collect::<Vec<_>>();
        let first_source = values(&item["content"]).iter().find_map(|part| {
            matches!(part["type"].as_str(), Some("image" | "localImage"))
                .then(|| part["url"].as_str().or_else(|| part["path"].as_str()))
                .flatten()
        });
        if !pictures.is_empty() {
            bubble = bubble.child(div().flex().flex_wrap().gap(px(7.)).children(pictures));
        }
        let width = text
            .lines()
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(0) as f32
            * 6.7
            + 25.;
        div()
            .id(SharedString::from(format!("your-message-{id}")))
            .role(gpui::accesskit::Role::Article)
            .aria_label("Your message")
            .self_end()
            .min_w(px(76.))
            .w(px(width.max(if first_source.is_some() {
                130.
            } else {
                76.
            })))
            .max_w(relative(0.9))
            .flex()
            .flex_col()
            .child(bubble)
            .child(self.message_actions(id, &text, first_source, turn, rewind_block, true, cx))
            .into_any_element()
    }

    fn message_actions(
        &self,
        id: &str,
        text: &str,
        picture: Option<&str>,
        turn: Option<&str>,
        why: Option<&'static str>,
        user: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut actions = div()
            .id(SharedString::from(format!("actions-{id}")))
            .mt(px(3.))
            .flex()
            .gap(px(2.))
            .when(user, |element| element.justify_end());
        if !text.is_empty() || picture.is_some() {
            let text = text.to_owned();
            let picture = picture.map(|source| image_key(self.chat.as_deref(), source));
            actions = actions.child(
                icon_button(
                    "copy-message",
                    if text.is_empty() {
                        "Copy image"
                    } else {
                        "Copy message"
                    },
                    "copy",
                    MUTED,
                )
                .w(px(26.))
                .h(px(24.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !text.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    } else if let Some(image) = picture
                        .and_then(|key| this.image_cache.get(&key))
                        .and_then(|entry| entry.as_ref().ok())
                    {
                        cx.write_to_clipboard(ClipboardItem::new_image(image));
                    } else {
                        this.report("This image is unavailable.".into(), cx);
                    }
                })),
            );
        }
        if let Some(turn) = turn {
            let id = turn.to_owned();
            let control = icon_button(
                "rewind-turn",
                why.unwrap_or("Rewind chat and files"),
                "rotate-ccw",
                MUTED,
            )
            .w(px(26.))
            .h(px(24.));
            actions = actions.child(if why.is_some() {
                control.opacity(0.42)
            } else {
                control.on_click(
                    cx.listener(move |this, _, window, cx| this.rewind(id.clone(), window, cx)),
                )
            });
        }
        actions.into_any_element()
    }

    fn rewind(&mut self, turn: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.chat.clone() else {
            return;
        };
        if self.busy() {
            return;
        }
        let prompt = window.prompt(PromptLevel::Warning, "Rewind chat and files",
            Some("Remove this message and all later turns, and restore the project files changed during those turns?"),
            &["Rewind", "Cancel"], cx);
        let state = self.state.clone();
        self.pending.insert(id.clone());
        cx.emit(ConversationEvent::ActivityChanged);
        cx.notify();
        cx.spawn(async move |entity, cx| {
            let result = if prompt.await == Ok(0) {
                Some(
                    codex_action(
                        &state,
                        kraiven_core::codex::Action::Rewind {
                            chat_id: id.clone(),
                            turn_id: turn,
                        },
                    )
                    .await,
                )
            } else {
                None
            };
            let _ = entity.update(cx, |this, cx| {
                this.pending.remove(&id);
                match result {
                    Some(Ok(value)) => {
                        let removed = values(&value["removedTurnIds"]);
                        if let Some(thread) = this.threads.get_mut(&id) {
                            thread
                                .turns
                                .retain(|turn| !removed.iter().any(|id| id == turn.id()));
                            thread.usage = None;
                            thread.error = None;
                        }
                        let _ = this
                            .prefs
                            .set(&format!("kraiven-context:{id}"), String::new());
                        cx.emit(ConversationEvent::FilesChanged);
                    }
                    Some(Err(error)) => this.report(error, cx),
                    None => {}
                }
                cx.emit(ConversationEvent::ActivityChanged);
                cx.notify();
            });
        })
        .detach();
    }

    fn tools(
        &mut self,
        id: &str,
        items: &[&Value],
        running: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut counters = [0; 4];
        let mut failed = 0;
        let mut read = HashSet::new();
        let mut active = None;
        for item in items {
            let kind = string(&item["type"]);
            let index = match kind {
                "commandExecution" => 0,
                "fileChange" => 1,
                "mcpToolCall" => 2,
                _ => 3,
            };
            counters[index] += 1;
            if kind == "commandExecution" {
                for action in values(&item["commandActions"]) {
                    if action["type"] == "read"
                        && let Some(path) = action["path"].as_str()
                    {
                        read.insert(path);
                    }
                }
            }
            if running && item["status"] == "inProgress" {
                active = Some(tool_description(item));
            }
            failed += usize::from(tool_failed(item));
        }
        let categories = [
            (counters[0], "command", "commands"),
            (read.len(), "file read", "files read"),
            (counters[1], "patch", "patches"),
            (counters[2], "integration", "integrations"),
            (counters[3], "tool call", "tool calls"),
        ];
        let label = categories
            .iter()
            .filter(|(count, _, _)| *count > 0)
            .map(|(count, single, plural)| {
                format!("{count} {}", if *count == 1 { single } else { plural })
            })
            .collect::<Vec<_>>()
            .join(" · ");
        let key = format!("tools-{id}");
        let open = self.open_sections.contains(&key);
        let mut row = disclosure_row(
            key.clone(),
            open,
            label,
            if active.is_some() {
                "loader-circle"
            } else {
                "wrench"
            },
            cx,
        )
        .children(active.map(|label| div().font_family(MONO).min_w_0().truncate().child(label)))
        .children((failed != 0).then(|| {
            div()
                .text_color(rgb(ERROR))
                .child(format!("{failed} failed"))
        }));
        let mut result = div()
            .flex()
            .flex_col()
            .min_w_0()
            .rounded(px(6.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(LINE));
        if open {
            row = row.border_b_1().border_color(rgb(LINE));
            let list = div().children(items.iter().enumerate().map(|(index, item)| {
                let description = tool_description(item);
                let error = error_message(&item["error"]);
                let status = item["exitCode"]
                    .as_i64()
                    .map(|code| format!("Exit {code}"))
                    .or_else(|| {
                        (running && item["status"] == "inProgress").then_some("Running…".into())
                    })
                    .or_else(|| tool_failed(item).then_some("Failed".into()));
                let output = item["aggregatedOutput"]
                    .as_str()
                    .filter(|output| !output.is_empty());
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(px(4.))
                    .px(px(8.))
                    .py(px(5.))
                    .border_color(rgb(LINE))
                    .when(index > 0, |row| row.border_t_1())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .justify_between()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(MONO)
                                    .child(description),
                            )
                            .children(status.map(|status| {
                                div()
                                    .flex_none()
                                    .text_color(rgb(if tool_failed(item) { ERROR } else { MUTED }))
                                    .child(status)
                            })),
                    )
                    .children(error.map(|error| div().text_color(rgb(ERROR)).child(error)))
                    .children(output.map(|output| {
                        div()
                            .id(("tool-output", index))
                            .max_h(px(240.))
                            .overflow_y_scroll()
                            .rounded(px(6.))
                            .bg(rgb(RAIL))
                            .px(px(10.))
                            .py(px(7.))
                            .font_family(MONO)
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .child(self.read_only(
                                format!("{key}-{index}-output"),
                                output.to_owned(),
                                cx,
                            ))
                    }))
            }));
            result = result.child(row).child(list);
        } else {
            result = result.child(row);
        }
        result.into_any_element()
    }

    fn plan(&self, id: &str, steps: &[Value], cx: &mut Context<Self>) -> AnyElement {
        let key = format!("turn-plan-{id}");
        let open = self.open_sections.contains(&key);
        let complete = steps
            .iter()
            .filter(|step| step["status"] == "completed")
            .count();
        let row = disclosure_row(key, open, "Plan".into(), "list-checks", cx).child(
            div()
                .ml_auto()
                .text_color(rgb(MUTED))
                .child(format!("{complete}/{}", steps.len())),
        );
        div()
            .flex()
            .flex_col()
            .rounded(px(6.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(LINE))
            .child(row)
            .children(open.then(|| {
                div()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .p(px(5.))
                    .children(steps.iter().map(|step| {
                        div()
                            .flex()
                            .items_start()
                            .gap(px(7.))
                            .px(px(4.))
                            .py(px(2.))
                            .text_color(rgb(MUTED))
                            .child(icon(
                                match string(&step["status"]) {
                                    "completed" => "check",
                                    "inProgress" => "loader-circle",
                                    _ => "circle",
                                },
                                14.,
                                ACCENT,
                            ))
                            .child(string(&step["step"]).to_owned())
                    }))
            }))
            .into_any_element()
    }

    fn changed(&mut self, id: &str, files: Vec<ChangedFile>, cx: &mut Context<Self>) -> AnyElement {
        let total_added = files.iter().map(|file| file.added).sum();
        let total_removed = files.iter().map(|file| file.removed).sum();
        let title = if files.len() == 1 {
            "1 file changed".into()
        } else {
            format!("{} files changed", files.len())
        };
        let mut result = div()
            .flex()
            .flex_col()
            .min_w_0()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(LINE_STRONG))
            .rounded(px(8.))
            .child(
                div()
                    .min_h(px(33.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .child(icon("git-compare", 15., MUTED))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(line_counts(total_added, total_removed)),
            );
        for file in files {
            let target = self
                .folder
                .as_ref()
                .and_then(|(_, root)| images::relative_file(root, &file.path));
            let display = target.as_deref().unwrap_or(&file.path);
            let (directory, name) = display.rsplit_once('/').unwrap_or(("", display));
            let key = format!("turn-file-{id}-{}", file.path);
            let open = self.open_sections.contains(&key);
            let row = disclosure_row(key.clone(), open, name.to_owned(), "file-code2", cx)
                .font_family(MONO)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.))
                        .child(directory.to_owned()),
                )
                .child(div().ml_auto().child(line_counts(file.added, file.removed)));
            let mut entry = div()
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(rgb(LINE))
                .child(row);
            if open {
                let diff = if file.diff.is_empty() {
                    div()
                        .p(px(8.))
                        .text_color(rgb(MUTED))
                        .child("No patch details were recorded.")
                        .into_any_element()
                } else {
                    render_diff(&key, &file.diff)
                };
                entry = entry.child(diff);
                if let Some(path) = target.filter(|_| !file.deleted) {
                    entry = entry.child(
                        button(
                            "open-changed-file",
                            "Open in editor",
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child("Open in editor")
                                .child(icon("arrow-up-right", 13., ACCENT)),
                        )
                        .self_start()
                        .h(px(26.))
                        .text_color(rgb(ACCENT))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ConversationEvent::OpenFile {
                                path: path.clone(),
                                line: None,
                                column: None,
                            })
                        })),
                    );
                }
            }
            result = result.child(entry);
        }
        result.into_any_element()
    }

    fn render_approval(&mut self, event: &Value, cx: &mut Context<Self>) -> AnyElement {
        let params = &event["params"];
        let method = string(&event["method"]);
        let ask = method == "item/tool/requestUserInput";
        let key = approval_key(event);
        let title = if ask {
            "Codex needs an answer"
        } else if params["command"].is_string() {
            "Approve command"
        } else if method.contains("fileChange") {
            "Approve file changes"
        } else {
            "Grant permissions"
        };
        let mut content = div()
            .id(SharedString::from(key.clone()))
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(7.))
            .bg(rgb(0x2a2720))
            .border_1()
            .border_color(rgb(0x5b4b36))
            .rounded(px(8.))
            .p(px(12.))
            .role(gpui::accesskit::Role::Group)
            .aria_label(title)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(WARN))
                    .child(icon("circle-alert", 16., WARN))
                    .child(title),
            );
        if let Some(reason) = params["reason"].as_str() {
            content = content.child(div().child(reason.to_owned()));
        }
        if let Some(command) = params["command"].as_str() {
            content = content.child(
                div()
                    .rounded(px(6.))
                    .bg(rgb(RAIL))
                    .px(px(10.))
                    .py(px(7.))
                    .font_family(MONO)
                    .text_size(px(12.))
                    .child(self.read_only(format!("{key}-command"), command.to_owned(), cx)),
            );
        }
        if let Some(root) = params["grantRoot"]
            .as_str()
            .or_else(|| params["cwd"].as_str())
        {
            content = content.child(
                div()
                    .font_family(MONO)
                    .text_size(px(12.))
                    .child(root.to_owned()),
            );
        }
        if !params["permissions"].is_null() {
            content = content.child(
                div()
                    .rounded(px(6.))
                    .bg(rgb(RAIL))
                    .px(px(10.))
                    .py(px(7.))
                    .font_family(MONO)
                    .text_size(px(12.))
                    .child(self.read_only(
                        format!("{key}-permissions"),
                        serde_json::to_string_pretty(&params["permissions"]).unwrap_or_default(),
                        cx,
                    )),
            );
        }
        let mut answered = true;
        for (index, question) in values(&params["questions"]).iter().enumerate() {
            let id = format!("{key}:{}", string(&question["id"]));
            let options = values(&question["options"]);
            let label = question["question"].as_str().unwrap_or("Answer");
            let mut block = div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(4.))
                .child(label.to_owned());
            if !options.is_empty() {
                let choice = self.choices.get(&id);
                answered &= choice.is_some();
                block = block.child(
                    div().flex().flex_wrap().gap(px(4.)).children(
                        options
                            .iter()
                            .enumerate()
                            .filter_map(|(option_index, option)| {
                                let label = option["label"].as_str()?.to_owned();
                                let active = choice == Some(&label);
                                let value = label.clone();
                                let id = id.clone();
                                let info = string(&option["description"]).to_owned();
                                Some(
                                    button(
                                        ("approval-option", index * 100 + option_index),
                                        label.clone(),
                                        div()
                                            .flex()
                                            .flex_col()
                                            .items_start()
                                            .child(label)
                                            .children((!info.is_empty()).then(|| {
                                                div()
                                                    .text_color(rgb(MUTED))
                                                    .text_size(px(11.))
                                                    .child(info)
                                            })),
                                    )
                                    .h_auto()
                                    .py(px(4.))
                                    .bg(rgb(if active { SELECTED } else { CONTROL }))
                                    .text_color(rgb(if active { ACCENT } else { TEXT }))
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.choices.insert(id.clone(), value.clone());
                                            cx.notify();
                                        },
                                    )),
                                )
                            }),
                    ),
                );
            } else {
                let input = self.answers.entry(id).or_insert_with(|| {
                    let entity = cx.new(|cx| {
                        let mut input = TextInput::new(
                            if question["isSecret"] == true {
                                InputMode::Secret
                            } else {
                                InputMode::SingleLine
                            },
                            "",
                            cx,
                        );
                        input.set_label(label.to_owned(), cx);
                        input
                    });
                    cx.observe(&entity, |_, _, cx| cx.notify()).detach();
                    entity
                });
                answered &= !input.read(cx).value().trim().is_empty();
                block = block.child(
                    div()
                        .w_full()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgb(LINE_STRONG))
                        .bg(rgb(CONTROL))
                        .px(px(7.))
                        .py(px(4.))
                        .child(input.clone()),
                );
            }
            content = content.child(block);
        }
        let disabled = self.approving.contains(&key);
        let accepted = event.clone();
        let declined = event.clone();
        let accept = primary("accept-request", if ask { "Reply" } else { "Approve once" });
        let decline = secondary(
            "decline-request",
            if ask { "Skip" } else { "Decline" },
            if ask { "Skip" } else { "Decline" },
        );
        content
            .child(
                div()
                    .flex()
                    .justify_end()
                    .items_center()
                    .gap(px(7.))
                    .child(if disabled {
                        decline.opacity(0.45)
                    } else {
                        decline.on_click(cx.listener(move |this, _, _, cx| {
                            this.respond(declined.clone(), false, cx)
                        }))
                    })
                    .child(if disabled || !answered {
                        accept.opacity(0.45)
                    } else {
                        accept.on_click(cx.listener(move |this, _, _, cx| {
                            this.respond(accepted.clone(), true, cx)
                        }))
                    }),
            )
            .into_any_element()
    }

    fn respond(&mut self, event: Value, accepted: bool, cx: &mut Context<Self>) {
        let Some(chat) = event["params"]["threadId"].as_str().map(str::to_owned) else {
            return;
        };
        let key = approval_key(&event);
        if !self.approving.insert(key.clone()) {
            return;
        }
        let answers = (accepted && event["method"] == "item/tool/requestUserInput").then(|| {
            Value::Object(
                values(&event["params"]["questions"])
                    .iter()
                    .filter_map(|question| {
                        let id = question["id"].as_str()?;
                        let answer_id = format!("{key}:{id}");
                        let answer = self.choices.get(&answer_id).cloned().or_else(|| {
                            self.answers
                                .get(&answer_id)
                                .map(|input| input.read(cx).value().to_owned())
                        })?;
                        Some((id.to_owned(), json!({"answers": [answer]})))
                    })
                    .collect(),
            )
        });
        let account_id = string(&event["accountId"]).to_owned();
        let request_id = event["requestId"].clone();
        let state = self.state.clone();
        cx.spawn(async move |entity, cx| {
            let action = kraiven_core::codex::Action::Approve {
                account_id,
                request_id,
                accepted,
                answers,
            };
            let result = codex_action(&state, action).await;
            let _ = entity.update(cx, |this, cx| {
                this.approving.remove(&key);
                match result {
                    Ok(_) => {
                        this.answers.retain(|id, _| !id.starts_with(&key));
                        this.choices.retain(|id, _| !id.starts_with(&key));
                        if let Some(thread) = this.threads.get_mut(&chat) {
                            thread.resolve(&event["requestId"], &event["accountId"]);
                        }
                        cx.emit(ConversationEvent::ActivityChanged);
                    }
                    Err(error) => this.report(error, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn image_card(
        &mut self,
        id: &str,
        source: &str,
        alt: &str,
        thumbnail: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let image_id = image_key(self.chat.as_deref(), source);
        let key = SharedString::from(format!("chat-image-{id}"));
        let cached = self.image_cache.get(&image_id).cloned();
        if cached.is_none() && self.loading_images.insert(image_id) {
            let chat = self.chat.clone();
            let source = source.to_owned();
            let state = self.state.clone();
            cx.spawn(async move |entity, cx| {
                let source = cx
                    .background_executor()
                    .spawn(async move {
                        if let Some(image) = images::inline(&source) {
                            return ImageSource::Loaded(Ok(image));
                        }
                        if images::valid_remote(&source) {
                            return ImageSource::Loaded(images::remote(&source));
                        }
                        ImageSource::Local(local_image_path(&source))
                    })
                    .await;
                let image = match source {
                    ImageSource::Loaded(result) => result,
                    ImageSource::Local(Some(path)) if chat.is_some() => {
                        match kraiven_core::read_chat_image(&state, chat.unwrap(), path).await {
                            Ok(image) => {
                                cx.background_executor()
                                    .spawn(async move {
                                        images::inline(&image)
                                            .ok_or("This image is unavailable.".into())
                                    })
                                    .await
                            }
                            Err(error) => Err(error),
                        }
                    }
                    _ => Err("This image is unavailable.".into()),
                };
                let _ = entity.update(cx, |this, cx| {
                    this.loading_images.remove(&image_id);
                    this.image_cache.insert(image_id, image);
                    if this.follow {
                        this.timeline.scroll_to_bottom();
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        match cached {
            Some(Ok(image)) => {
                let title = alt.to_owned();
                let preview = image.clone();
                let image = img(image).w_full().h_full().object_fit(ObjectFit::Contain);
                button(key, title.clone(), image)
                    .self_start()
                    .w(px(if thumbnail { 104. } else { 360. }))
                    .max_w_full()
                    .h(px(if thumbnail { 96. } else { 260. }))
                    .px_0()
                    .bg(rgb(RAIL))
                    .border_1()
                    .border_color(rgb(LINE_STRONG))
                    .overflow_hidden()
                    .role(gpui::accesskit::Role::Image)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.preview = Some((title.clone(), preview.clone()));
                        window.focus(&this.preview_focus, cx);
                        cx.notify();
                    }))
                    .into_any_element()
            }
            _ => div()
                .id(key)
                .flex()
                .items_center()
                .gap(px(6.))
                .self_start()
                .px(px(8.))
                .py(px(6.))
                .border_1()
                .border_color(rgb(LINE))
                .rounded(px(5.))
                .text_color(rgb(MUTED))
                .text_size(px(11.))
                .child(icon("image", 15., MUTED))
                .child(if cached.is_none() {
                    "Loading image…"
                } else {
                    "Image unavailable"
                })
                .into_any_element(),
        }
    }
}

enum ImageSource {
    Loaded(Result<Arc<Image>, String>),
    Local(Option<String>),
}

fn image_key(chat: Option<&str>, source: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    chat.hash(&mut hasher);
    source.hash(&mut hasher);
    hasher.finish()
}

fn primary(id: &'static str, text: &'static str) -> Stateful<Div> {
    button_with_hover(id, text, text, 0xb7ebd7)
        .h(px(34.))
        .px(px(10.))
        .bg(rgb(ACCENT))
        .text_color(rgb(INK))
        .font_weight(FontWeight::SEMIBOLD)
}

fn secondary(id: &'static str, label: &'static str, content: impl IntoElement) -> Stateful<Div> {
    button(id, label, content)
        .h(px(34.))
        .px(px(10.))
        .bg(rgb(CONTROL))
        .border_1()
        .border_color(rgb(LINE_STRONG))
        .font_weight(FontWeight::SEMIBOLD)
}

fn status_row(name: &'static str, text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(7.))
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(rgb(MUTED))
        .child(icon(name, 14., MUTED))
        .child(text.into())
}

fn turn_time(turn: &Turn) -> Option<(&'static str, String)> {
    let running = turn.status() == "inProgress";
    let label = match turn.status() {
        "inProgress" => "Working",
        "interrupted" => "Stopped",
        "failed" => "Failed",
        _ => "Worked",
    };
    let start = turn.data["startedAt"]
        .as_u64()
        .map(|time| time.saturating_mul(1000))
        .or(turn.started);
    let elapsed = if running {
        start.map(|start| now_ms().saturating_sub(start))
    } else {
        turn.data["durationMs"].as_u64().or_else(|| {
            let end = turn.data["completedAt"]
                .as_u64()
                .map(|time| time.saturating_mul(1000))
                .or(turn.finished)?;
            Some(end.saturating_sub(start?))
        })
    };
    if label == "Worked" && elapsed.is_none() {
        return None;
    }
    let label = if let Some(elapsed) = elapsed {
        let sec = elapsed / 1000;
        let mut duration = Vec::new();
        if sec >= 3600 {
            duration.push(format!("{}h", sec / 3600));
        }
        if sec >= 60 {
            duration.push(format!("{}m", sec / 60 % 60));
        }
        duration.push(format!("{}s", sec % 60));
        format!(
            "{label} {} {}",
            if matches!(label, "Failed" | "Stopped") {
                "after"
            } else {
                "for"
            },
            duration.join(" ")
        )
    } else {
        format!("{label}{}", if running { "…" } else { "" })
    };
    Some((if running { "loader-circle" } else { "clock3" }, label))
}

fn disclosure_row(
    key: String,
    open: bool,
    label: String,
    image: &'static str,
    cx: &mut Context<Conversation>,
) -> Stateful<Div> {
    button(
        SharedString::from(key.clone()),
        label.clone(),
        div()
            .flex()
            .items_center()
            .gap(px(7.))
            .min_w_0()
            .child(icon(
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                14.,
                MUTED,
            ))
            .child(icon(image, 14., MUTED))
            .child(div().truncate().child(label)),
    )
    .min_h(px(29.))
    .h_auto()
    .w_full()
    .justify_start()
    .gap(px(6.))
    .px(px(8.))
    .py(px(4.))
    .text_color(rgb(MUTED))
    .text_size(px(12.))
    .on_click(cx.listener(move |this, _, _, cx| {
        if !this.open_sections.remove(&key) {
            this.open_sections.insert(key.clone());
        }
        cx.notify();
    }))
}

fn is_tool(kind: &str) -> bool {
    matches!(
        kind,
        "commandExecution"
            | "fileChange"
            | "mcpToolCall"
            | "dynamicToolCall"
            | "collabAgentToolCall"
            | "webSearch"
    )
}

fn tool_failed(item: &Value) -> bool {
    matches!(item["status"].as_str(), Some("failed" | "declined"))
        || item["success"] == false
        || item["exitCode"].as_i64().is_some_and(|code| code != 0)
}

fn tool_description(item: &Value) -> String {
    let tool = item["tool"].as_str();
    match string(&item["type"]) {
        "commandExecution" => item["command"].as_str().unwrap_or("Command").into(),
        "mcpToolCall" => {
            let parts = [item["server"].as_str(), tool]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>();
            if parts.is_empty() {
                "Integration".into()
            } else {
                parts.join(" / ")
            }
        }
        "dynamicToolCall" => tool.unwrap_or("Tool").into(),
        "collabAgentToolCall" => {
            tool.map_or("Subagent".into(), |tool| format!("Subagent · {tool}"))
        }
        "webSearch" => item["query"]
            .as_str()
            .map_or("Web search".into(), |query| format!("Search · {query}")),
        "fileChange" => {
            let paths = values(&item["changes"])
                .iter()
                .filter_map(|change| string(&change["path"]).rsplit('/').next())
                .collect::<Vec<_>>();
            if paths.is_empty() {
                "File changes".into()
            } else {
                paths.join(", ")
            }
        }
        kind => item["name"].as_str().unwrap_or(kind).into(),
    }
}

fn approval_key(event: &Value) -> String {
    format!(
        "approval:{}:{}",
        string(&event["accountId"]),
        event["requestId"]
    )
}

struct ChangedFile {
    path: String,
    diff: String,
    deleted: bool,
    added: usize,
    removed: usize,
}

fn counts(diff: &str) -> (usize, usize) {
    let mut in_hunk = false;
    let (mut added, mut removed) = (0, 0);
    for line in diff.lines() {
        if line.starts_with("@@") {
            in_hunk = true;
        }
        if in_hunk {
            added += usize::from(line.starts_with('+'));
            removed += usize::from(line.starts_with('-'));
        }
    }
    (added, removed)
}

fn changed_files(turn: &Turn) -> Vec<ChangedFile> {
    let mut result = BTreeMap::<String, ChangedFile>::new();
    for change in turn
        .items
        .iter()
        .filter(|item| {
            item["type"] == "fileChange"
                && (item["status"].is_null() || item["status"] == "completed")
        })
        .flat_map(|item| values(&item["changes"]))
    {
        let Some(path) = change["path"].as_str() else {
            continue;
        };
        let kind = string(&change["kind"]["type"]);
        let name = change["kind"]["move_path"]
            .as_str()
            .or_else(|| change["kind"]["movePath"].as_str())
            .unwrap_or(path);
        if name != path {
            result.remove(path);
        }
        let diff = string(&change["diff"]);
        let diff = if !diff.is_empty() && !diff.contains("@@") && matches!(kind, "add" | "delete") {
            let lines = diff.lines().count();
            let (header, prefix) = if kind == "add" {
                (format!("@@ -0,0 +1,{lines} @@"), '+')
            } else {
                (format!("@@ -1,{lines} +0,0 @@"), '-')
            };
            std::iter::once(header)
                .chain(diff.lines().map(|line| format!("{prefix}{line}")))
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            diff.to_owned()
        };
        let (added, removed) = counts(&diff);
        let entry = result.entry(name.to_owned()).or_insert(ChangedFile {
            path: name.to_owned(),
            diff: String::new(),
            deleted: kind == "delete",
            added: 0,
            removed: 0,
        });
        if !diff.is_empty() && entry.diff != diff {
            if !entry.diff.is_empty() {
                entry.diff.push('\n');
            }
            entry.diff.push_str(&diff);
            entry.added += added;
            entry.removed += removed;
        }
        entry.deleted = kind == "delete";
    }
    for (offset, start) in turn
        .diff
        .match_indices("diff --git ")
        .filter(|(offset, _)| *offset == 0 || turn.diff.as_bytes()[offset - 1] == b'\n')
    {
        let suffix = &turn.diff[offset + start.len()..];
        let end = suffix.find("\ndiff --git ").unwrap_or(suffix.len());
        let block = &turn.diff[offset..offset + start.len() + end];
        let header = block
            .lines()
            .take_while(|line| !line.starts_with("@@"))
            .collect::<Vec<_>>();
        let old = header.iter().find_map(|line| line.strip_prefix("--- "));
        let new = header.iter().find_map(|line| line.strip_prefix("+++ "));
        let rename = header
            .iter()
            .find_map(|line| line.strip_prefix("rename to "));
        let target = if new == Some("/dev/null") {
            old
        } else {
            new.or(rename)
        };
        let Some(target) = target else {
            continue;
        };
        let raw = target.split('\t').next().unwrap_or(target);
        let decoded = decode_git_path(raw);
        let path = decoded
            .strip_prefix("a/")
            .or_else(|| decoded.strip_prefix("b/"))
            .unwrap_or(&decoded)
            .to_owned();
        let (added, removed) = counts(block);
        let matching = result
            .keys()
            .find(|existing| existing.ends_with(&format!("/{path}")) || *existing == &path)
            .cloned();
        let path = matching.unwrap_or(path);
        result.insert(
            path.clone(),
            ChangedFile {
                path,
                diff: block.to_owned(),
                deleted: new == Some("/dev/null"),
                added,
                removed,
            },
        );
    }
    result.into_values().collect()
}

fn decode_git_path(path: &str) -> String {
    let Some(path) = path
        .strip_prefix('"')
        .and_then(|path| path.strip_suffix('"'))
    else {
        return path.to_owned();
    };
    let mut bytes = path.bytes().peekable();
    let mut result = Vec::with_capacity(path.len());
    while let Some(value) = bytes.next() {
        if value != b'\\' {
            result.push(value);
            continue;
        }
        let Some(code) = bytes.next() else {
            break;
        };
        match code {
            b'0'..=b'7' => {
                let mut value = code - b'0';
                for _ in 0..2 {
                    if let Some(next @ b'0'..=b'7') = bytes.peek().copied() {
                        bytes.next();
                        value = value.saturating_mul(8).saturating_add(next - b'0');
                    }
                }
                result.push(value);
            }
            b't' => result.push(b'\t'),
            b'r' => result.push(b'\r'),
            b'n' => result.push(b'\n'),
            _ => result.push(code),
        }
    }
    String::from_utf8_lossy(&result).into_owned()
}

fn line_counts(added: usize, removed: usize) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .flex_none()
        .font_family(MONO)
        .text_size(px(11.))
        .children((added > 0).then(|| div().text_color(rgb(ACCENT)).child(format!("+{added}"))))
        .children((removed > 0).then(|| div().text_color(rgb(ERROR)).child(format!("−{removed}"))))
}

fn render_diff(key: &str, content: &str) -> AnyElement {
    let mut in_hunk = false;
    let rows = content
        .split('\n')
        .map(|line| {
            let heading = line.starts_with("@@");
            if heading {
                in_hunk = true;
            }
            let added = in_hunk && line.starts_with('+');
            let removed = in_hunk && line.starts_with('-');
            div()
                .min_w_full()
                .whitespace_nowrap()
                .px(px(8.))
                .bg(rgb(if added {
                    0x203930
                } else if removed {
                    0x3a2825
                } else {
                    RAIL
                }))
                .text_color(rgb(if added {
                    ACCENT
                } else if removed {
                    ERROR
                } else if heading {
                    MUTED
                } else {
                    TEXT
                }))
                .child(line.to_owned())
        })
        .collect::<Vec<_>>();
    div()
        .id(SharedString::from(format!("{key}-diff")))
        .max_h(px(300.))
        .overflow_scroll()
        .font_family(MONO)
        .text_size(px(12.))
        .line_height(px(18.))
        .bg(rgb(RAIL))
        .child(
            div()
                .flex()
                .flex_col()
                .items_start()
                .min_w_full()
                .children(rows),
        )
        .into_any_element()
}
