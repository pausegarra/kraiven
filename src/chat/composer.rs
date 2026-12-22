use std::{collections::BTreeSet, ops::Range};

use gpui::{prelude::*, *};

use super::input::InputEvent;
use super::*;

const LINE_INPUT: u32 = 0x6b8278;
const LINE_STRONG: u32 = 0x3c504a;
const INK: u32 = 0x122a22;

const COMMANDS: &[(&str, &str, bool)] = &[
    ("skills", "Browse available skills", false),
    ("new", "Start a new chat", false),
    ("model", "Choose a model and reasoning effort", false),
    ("plan", "Toggle Plan mode", false),
    (
        "review",
        "Review uncommitted changes or add review instructions",
        false,
    ),
    ("compact", "Compact this chat’s context", true),
    ("fork", "Start a new chat from this chat’s history", true),
    ("rename", "Rename this chat", true),
];

pub(super) fn command(text: &str) -> Option<(&'static str, String)> {
    let text = text.trim().strip_prefix('/')?;
    let (name, args) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    COMMANDS
        .iter()
        .find(|(entry, _, _)| entry.eq_ignore_ascii_case(name))
        .map(|(entry, _, _)| (*entry, args.trim().to_owned()))
}

pub(super) fn mentioned_skills(text: &str) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    let mut chars = text.char_indices().peekable();
    let mut boundary = true;
    while let Some((index, ch)) = chars.next() {
        if boundary && ch == '@' && chars.peek().is_some_and(|(_, next)| *next == '"') {
            chars.next();
            while let Some((_, inner)) = chars.next() {
                if inner == '"' {
                    break;
                }
                if inner == '\\' {
                    chars.next();
                }
            }
        } else if boundary && ch == '$' {
            let start = index + 1;
            let name = text[start..]
                .split(|ch: char| !skill_char(ch))
                .next()
                .unwrap_or_default()
                .trim_matches(':');
            if !name.is_empty() {
                result.insert(name.to_owned());
            }
        }
        boundary = ch.is_whitespace() || ch == '(';
    }
    result
}

fn skill_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-' | ':') || ('\u{300}'..='\u{36f}').contains(&ch)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Skill,
    Command,
}

#[derive(Clone, PartialEq, Eq)]
struct Trigger {
    kind: Kind,
    query: String,
    range: Range<usize>,
}

fn trigger(text: &str, caret: usize) -> Option<Trigger> {
    let prefix = &text[..caret];
    let suffix = &text[caret..];
    let trimmed = prefix.trim_start();
    if let Some(query) = trimmed.strip_prefix('/')
        && query.bytes().all(|byte| byte.is_ascii_alphabetic())
        && suffix.bytes().all(|byte| byte.is_ascii_alphabetic())
    {
        return Some(Trigger {
            kind: Kind::Command,
            query: query.to_lowercase(),
            range: prefix.len() - trimmed.len()..text.len(),
        });
    }

    for (start, marker) in prefix.char_indices().rev().filter(|(index, ch)| {
        matches!(ch, '@' | '$')
            && text[..*index]
                .chars()
                .next_back()
                .is_none_or(|before| before.is_whitespace() || before == '(')
    }) {
        let query = &prefix[start + 1..];
        if marker == '$' && query.chars().all(skill_char) {
            let end = suffix
                .find(|ch: char| !skill_char(ch))
                .unwrap_or(suffix.len());
            return Some(Trigger {
                kind: Kind::Skill,
                query: query.to_owned(),
                range: start..caret + end,
            });
        }
        if marker == '@' {
            if let Some(quoted) = query.strip_prefix('"') {
                let mut escaped = false;
                for ch in quoted.chars() {
                    if !escaped && (ch == '"' || ch == '\n') {
                        return None;
                    }
                    escaped = !escaped && ch == '\\';
                }
                let mut end = 0;
                for ch in suffix.chars() {
                    if ch == '\n' {
                        break;
                    }
                    end += ch.len_utf8();
                    if !escaped && ch == '"' {
                        break;
                    }
                    escaped = !escaped && ch == '\\';
                }
                return Some(Trigger {
                    kind: Kind::File,
                    query: quoted.replace("\\\"", "\"").replace("\\\\", "\\"),
                    range: start..caret + end,
                });
            }
            if !query.chars().any(|ch| ch.is_whitespace() || ch == '"') {
                let end = suffix
                    .find(|ch: char| ch.is_whitespace() || ch == '"')
                    .unwrap_or(suffix.len());
                return Some(Trigger {
                    kind: Kind::File,
                    query: query.to_owned(),
                    range: start..caret + end,
                });
            }
        }
    }
    None
}

#[derive(Clone)]
enum Suggestion {
    File(String),
    Skill {
        name: String,
        path: String,
        description: String,
    },
    Command {
        name: &'static str,
        description: &'static str,
    },
}

#[derive(Default)]
pub(super) struct SuggestionState {
    trigger: Option<Trigger>,
    dismissed: Option<Trigger>,
    options: Vec<Suggestion>,
    index: usize,
    message: String,
    generation: u64,
    scroll: ScrollHandle,
}

impl SuggestionState {
    pub(super) fn is_open(&self) -> bool {
        self.trigger.is_some()
    }

    pub fn navigate(&mut self, direction: i32) -> bool {
        if self.trigger.is_none() || self.options.is_empty() {
            return false;
        }
        self.index = (self.index as i32 + direction).rem_euclid(self.options.len() as i32) as usize;
        self.scroll.scroll_to_item(self.index);
        true
    }

    pub fn dismiss(&mut self) {
        self.dismissed = self.trigger.take();
        self.options.clear();
        self.generation += 1;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Account,
    Permission,
    Model,
    Effort,
    Tier,
    Context,
}

impl Conversation {
    pub(super) fn update_suggestions(&mut self, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        let next = if input.is_composing()
            || !input.selection().is_empty()
            || self.folder.is_none()
            || self.archived()
        {
            None
        } else {
            trigger(input.value(), input.caret())
                .filter(|trigger| trigger.kind != Kind::Command || !self.busy())
        };
        if self.suggestions.dismissed.is_some() && self.suggestions.dismissed != next {
            self.suggestions.dismissed = None;
        }
        let next = next.filter(|candidate| self.suggestions.dismissed.as_ref() != Some(candidate));
        if self.suggestions.trigger == next {
            return;
        }
        self.suggestions.trigger = next.clone();
        self.suggestions.options.clear();
        self.suggestions.index = 0;
        self.suggestions.scroll.set_offset(point(px(0.), px(0.)));
        self.suggestions.generation += 1;
        let generation = self.suggestions.generation;
        let Some(next) = next else {
            return;
        };
        let state = self.state.clone();
        let project_id = self.project.clone();
        let draft_key = self.key();
        match next.kind {
            Kind::Command => {
                self.suggestions.message = "No matching commands.".into();
                self.suggestions.options = COMMANDS
                    .iter()
                    .filter(|(name, _, existing)| {
                        (!*existing || self.chat.is_some()) && name.starts_with(&next.query)
                    })
                    .map(|(name, description, _)| Suggestion::Command { name, description })
                    .collect();
            }
            Kind::File => {
                self.suggestions.message = "Searching workspace files…".into();
                cx.spawn(async move |entity, cx| {
                    if !next.query.is_empty() {
                        cx.background_executor()
                            .timer(Duration::from_millis(120))
                            .await;
                    }
                    if !entity
                        .update(cx, |this, _| {
                            this.key() == draft_key && this.suggestions.generation == generation
                        })
                        .unwrap_or(false)
                    {
                        return;
                    }
                    let result = kraiven_core::search_files(&state, project_id, next.query).await;
                    let _ = entity.update(cx, |this, cx| {
                        if this.key() != draft_key || this.suggestions.generation != generation {
                            return;
                        }
                        match result {
                            Ok(paths) => {
                                this.suggestions.options =
                                    paths.into_iter().map(Suggestion::File).collect();
                                this.suggestions.message = "No matching files.".into();
                            }
                            Err(error) => this.suggestions.message = error,
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Kind::Skill => {
                let Some(account_id) = self
                    .profile_id()
                    .filter(|_| self.is_online())
                    .map(str::to_owned)
                else {
                    self.suggestions.message = "Connect an account to find skills.".into();
                    return;
                };
                let skill_key = (project_id.clone(), account_id.clone());
                if self.skill_catalog.contains_key(&skill_key) {
                    self.populate_skills(&skill_key);
                    return;
                }
                self.suggestions.message = "Loading skills…".into();
                cx.spawn(async move |entity, cx| {
                    let result = codex_action(
                        &state,
                        kraiven_core::codex::Action::Skills {
                            account_id,
                            project_id,
                        },
                    )
                    .await
                    .map(|response| values(&response).to_vec());
                    let _ = entity.update(cx, |this, cx| {
                        this.skill_catalog.insert(skill_key.clone(), result);
                        if this.key() == draft_key
                            && this
                                .suggestions
                                .trigger
                                .as_ref()
                                .is_some_and(|trigger| trigger.kind == Kind::Skill)
                        {
                            this.populate_skills(&skill_key);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
    }

    fn populate_skills(&mut self, key: &(Option<String>, String)) {
        let Some(trigger) = &self.suggestions.trigger else {
            return;
        };
        let query = trigger.query.to_lowercase();
        let Some(result) = self.skill_catalog.get(key) else {
            return;
        };
        match result {
            Err(error) => self.suggestions.message = error.clone(),
            Ok(skills) => {
                self.suggestions.message = "No matching skills.".into();
                self.suggestions.options = skills
                    .iter()
                    .filter_map(|skill| {
                        let name = skill["name"].as_str()?;
                        name.to_lowercase()
                            .contains(&query)
                            .then(|| Suggestion::Skill {
                                name: name.to_owned(),
                                path: string(&skill["path"]).to_owned(),
                                description: skill["shortDescription"]
                                    .as_str()
                                    .unwrap_or_else(|| string(&skill["description"]))
                                    .to_owned(),
                            })
                    })
                    .collect();
                self.suggestions.options.sort_by_key(|skill| match skill {
                    Suggestion::Skill { name, .. } if name.to_lowercase() == query => 0,
                    Suggestion::Skill { name, .. } if name.to_lowercase().starts_with(&query) => 1,
                    _ => 2,
                });
            }
        }
    }

    pub(super) fn apply_suggestion(&mut self, complete: bool, cx: &mut Context<Self>) -> bool {
        let Some(trigger) = self.suggestions.trigger.clone() else {
            return false;
        };
        let Some(suggestion) = self
            .suggestions
            .options
            .get(self.suggestions.index)
            .cloned()
        else {
            return false;
        };
        let input = self.input.read(cx).value().to_owned();
        if trigger.range.end > input.len() {
            return false;
        }
        self.suggestions.dismiss();
        let mention = match suggestion {
            Suggestion::Command { name, .. } => {
                if complete
                    || name == "rename"
                    || self
                        .draft()
                        .is_some_and(|draft| !draft.attachments.is_empty())
                {
                    self.set_input(format!("/{name} "), None, cx);
                } else {
                    self.run_command(name, String::new(), cx);
                }
                return true;
            }
            Suggestion::File(path) => {
                let escaped = if path
                    .chars()
                    .any(|ch| ch.is_whitespace() || ch.is_control() || matches!(ch, '"' | '\\'))
                {
                    serde_json::to_string(&path).unwrap_or(path)
                } else {
                    path
                };
                format!("@{escaped}")
            }
            Suggestion::Skill { name, path, .. } => {
                self.drafts
                    .entry(self.key())
                    .or_default()
                    .skill_paths
                    .insert(name.clone(), path);
                format!("${name}")
            }
        };
        let suffix = &input[trigger.range.end..];
        let space = if suffix.starts_with(char::is_whitespace) {
            ""
        } else {
            " "
        };
        let next = format!("{}{mention}{space}{suffix}", &input[..trigger.range.start]);
        self.set_input(next, Some(trigger.range.start + mention.len() + 1), cx);
        true
    }

    pub(super) fn open_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.menu = if self.menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
        self.suggestions.dismiss();
        if self.menu == Some(Menu::Model) {
            self.model_index = 0;
            self.model_search
                .update(cx, |input, cx| input.set_value("", cx));
            self.focus_deferred(self.model_search.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn focus_deferred(&self, focus: FocusHandle, cx: &mut Context<Self>) {
        if let Some(window) = cx.active_window() {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| window.focus(&focus, cx));
            });
        }
    }

    pub(super) fn model_input_event(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        if self.menu != Some(Menu::Model) {
            return;
        }
        match event {
            InputEvent::Changed => self.model_index = 0,
            InputEvent::Next | InputEvent::Previous => {
                let count = self.visible_models(cx).count();
                if count > 0 {
                    let step = if matches!(event, InputEvent::Next) {
                        1
                    } else {
                        -1
                    };
                    self.model_index =
                        (self.model_index as i32 + step).rem_euclid(count as i32) as usize;
                }
            }
            InputEvent::Submit => {
                let model = self
                    .visible_models(cx)
                    .nth(self.model_index)
                    .and_then(|model| model["model"].as_str())
                    .map(str::to_owned);
                if let Some(model) = model {
                    self.choose_model(model, cx);
                }
            }
            InputEvent::Dismiss => {
                self.menu = None;
                self.focus_deferred(self.input.focus_handle(cx), cx);
            }
            _ => {}
        }
        cx.notify();
    }

    fn visible_models<'a>(&'a self, cx: &App) -> impl Iterator<Item = &'a serde_json::Value> {
        let query = self.model_search.read(cx).value().trim().to_lowercase();
        self.models().iter().filter(move |entry| {
            query.is_empty()
                || string(&entry["displayName"])
                    .to_lowercase()
                    .contains(&query)
                || string(&entry["model"]).to_lowercase().contains(&query)
        })
    }

    fn choose_images(&mut self, cx: &mut Context<Self>) {
        let key = self.key();
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach images".into()),
        });
        cx.spawn(async move |entity, cx| {
            let result = chosen.await;
            let _ = entity.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) if this.key() == key => {
                    this.add_images(paths.into_iter().map(ImageInput::Path).collect(), cx)
                }
                Ok(Err(error)) => this.report(error.to_string(), cx),
                _ => {}
            });
        })
        .detach();
    }

    fn choose_account(&mut self, account: String, cx: &mut Context<Self>) {
        self.account_choice = Some(account.clone());
        self.menu = None;
        self.suggestions = Default::default();
        self.drafts
            .entry(self.key())
            .or_default()
            .skill_paths
            .clear();
        self.check_account(account, cx);
        self.refresh_model_catalog(cx);
        self.sync_placeholder(cx);
        cx.notify();
    }

    fn choose_model(&mut self, id: String, cx: &mut Context<Self>) {
        let mut settings = self.settings();
        let same = settings.model.as_deref() == Some(id.as_str());
        if !same {
            settings.model = Some(id.clone());
            let model = self.model(Some(&id));
            settings.effort = settings.effort.filter(|effort| {
                model.is_some_and(|entry| {
                    values(&entry["supportedReasoningEfforts"])
                        .iter()
                        .any(|option| option["reasoningEffort"] == effort.as_str())
                })
            });
            settings.service_tier = None;
        }
        self.model_settings.insert(self.model_key(), settings);
        cx.notify();
    }

    pub(super) fn render_composer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.folder.as_ref()?;
        let key = self.key();
        let mut outer = div()
            .relative()
            .flex_none()
            .w_full()
            .max_w(px(806.))
            .px(px(if window.viewport_size().width <= px(620.) {
                13.
            } else {
                24.
            }))
            .pb(px(16.));
        if let Some(error) = self
            .error
            .clone()
            .or_else(|| self.thread().and_then(|thread| thread.error.clone()))
        {
            outer = outer.child(
                div()
                    .mb(px(8.))
                    .rounded(px(7.))
                    .bg(rgb(0x302420))
                    .text_color(rgb(ERROR))
                    .px(px(12.))
                    .py(px(8.))
                    .child(error),
            );
        }
        if let Some(error) = self
            .thread()
            .and_then(|thread| thread.history_error.clone())
        {
            outer = outer.child(
                div()
                    .mb(px(8.))
                    .rounded(px(7.))
                    .bg(rgb(0x302420))
                    .text_color(rgb(ERROR))
                    .px(px(12.))
                    .py(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(div().min_w_0().child(error))
                    .child(
                        button(
                            "retry-history",
                            "Retry loading history",
                            "Retry loading history",
                        )
                        .flex_none()
                        .bg(rgb(CONTROL))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(id) = this.chat.clone() {
                                this.load_history(id, cx);
                            }
                        })),
                    ),
            );
        }
        if self.archived() {
            return Some(
                outer
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .text_color(rgb(MUTED))
                            .child("Restore this chat in")
                            .child(
                                button(
                                    "show-chat-archives",
                                    "Show archived chats",
                                    if self.standalone {
                                        "Standalone archives"
                                    } else {
                                        "Project settings"
                                    },
                                )
                                .h(px(23.))
                                .text_color(rgb(ACCENT))
                                .on_click(cx.listener(
                                    |_, _, _, cx| cx.emit(ConversationEvent::ShowArchives),
                                )),
                            )
                            .child("to continue."),
                    )
                    .into_any_element(),
            );
        }

        let sending = self.turn_running();
        let stopping = self
            .thread()
            .is_some_and(|thread| thread.stop != StopState::Idle);
        let online = self.is_online();
        let attachments = self
            .draft()
            .map_or_else(Vec::new, |draft| draft.attachments.clone());
        let plan = self.draft().and_then(|draft| draft.plan).unwrap_or(false);
        let reading = self.draft().is_some_and(|draft| draft.reading_images);
        let supports_images = self.permits_images();
        let has_input = !self.input.read(cx).value().trim().is_empty();
        let can_send = !reading
            && (!self.is_pending() || sending)
            && if !sending && command(self.input.read(cx).value()).is_some() {
                true
            } else {
                online
                    && (has_input || !attachments.is_empty())
                    && (attachments.is_empty() || supports_images)
                    && (self.chat.is_none() || self.thread().is_some_and(|thread| thread.loaded))
            };
        let mode = self.data.permission_mode;
        let permission_label = permission_label(mode);
        let permission_color = if mode == PermissionMode::Full {
            WARN
        } else {
            MUTED
        };
        let profile_id = self.profile_id().map(str::to_owned);
        let profile = profile_id
            .as_ref()
            .and_then(|id| self.data.accounts.iter().find(|profile| &profile.id == id))
            .map(|profile| profile.label.clone());
        let settings = self.settings();
        let model = self.model(settings.model.as_deref());
        let model_label = model
            .and_then(|model| {
                model["displayName"]
                    .as_str()
                    .or_else(|| model["model"].as_str())
            })
            .map(str::to_owned)
            .or(settings.model.clone())
            .unwrap_or("Default model".into());
        let choice_effort = settings
            .effort
            .as_deref()
            .or_else(|| model.and_then(|model| model["defaultReasoningEffort"].as_str()));
        let mut options = div()
            .flex()
            .items_center()
            .gap(px(7.))
            .min_w_0()
            .overflow_hidden();
        let attach = icon_button("attach-images", "Attach images", "paperclip", MUTED)
            .w(px(27.))
            .h(px(28.))
            .flex_none();
        options = options.child(if self.is_pending() || reading {
            attach.opacity(0.45)
        } else {
            attach.on_click(cx.listener(|this, _, _, cx| this.choose_images(cx)))
        });
        let permission_trigger = button(
            "permission-trigger",
            permission_label,
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(icon(permission_icon(mode), 15., permission_color))
                .child(
                    div()
                        .text_color(rgb(if mode == PermissionMode::Full {
                            WARN
                        } else {
                            TEXT
                        }))
                        .truncate()
                        .child(permission_label),
                )
                .child(icon("chevron-down", 12., permission_color)),
        )
        .h(px(28.))
        .px(px(3.))
        .min_w_0();
        options = options.child(if self.busy() {
            permission_trigger.opacity(0.52)
        } else {
            permission_trigger
                .on_click(cx.listener(|this, _, _, cx| this.open_menu(Menu::Permission, cx)))
        });
        if self.chat.is_some() {
            options = options.child(
                div()
                    .max_w(px(126.))
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(MUTED))
                    .child(profile.unwrap_or("Codex".into())),
            );
        } else if !self.data.accounts.is_empty() {
            let trigger = button(
                "account-trigger",
                "Account for this chat",
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .child(profile.unwrap_or("Choose account".into())),
                    )
                    .child(icon("chevron-down", 12., MUTED)),
            )
            .h(px(28.))
            .px(px(4.))
            .max_w(px(130.))
            .min_w_0();
            options = options.child(if self.is_pending() {
                trigger.opacity(0.52)
            } else {
                trigger.on_click(cx.listener(|this, _, _, cx| this.open_menu(Menu::Account, cx)))
            });
        } else {
            options = options.child(
                button("connect-chat-account", "Connect account", "Connect account")
                    .h(px(28.))
                    .px(px(4.))
                    .text_color(rgb(ACCENT))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ConversationEvent::OpenAccounts))),
            );
        }
        let trigger = button(
            "model-trigger",
            "Choose a Codex model",
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .min_w_0()
                .child(div().min_w_0().truncate().child(model_label))
                .children(choice_effort.map(|effort| {
                    div()
                        .truncate()
                        .text_color(rgb(MUTED))
                        .child(effort_label(effort))
                }))
                .child(icon("chevron-down", 12., MUTED)),
        )
        .h(px(28.))
        .min_w_0()
        .px(px(5.));
        options = options.child(if !online || self.busy() || self.models().is_empty() {
            trigger.opacity(0.52)
        } else {
            trigger.on_click(cx.listener(|this, _, window, cx| {
                this.open_menu(Menu::Model, cx);
                if this.menu.is_some() {
                    window.focus(&this.model_search.focus_handle(cx), cx);
                }
            }))
        });
        let can_steer = can_send
            && !self.is_pending()
            && !stopping
            && self.thread().is_some_and(|thread| thread.active.is_some());
        let send = button_with_hover(
            if sending { "chat-stop" } else { "chat-send" },
            if stopping {
                "Stopping response"
            } else if sending {
                "Stop response (Esc)"
            } else {
                "Send message"
            },
            icon(
                if stopping {
                    "loader-circle"
                } else if sending {
                    "square"
                } else {
                    "arrow-up"
                },
                if sending { 15. } else { 19. },
                if sending { TEXT } else { INK },
            ),
            if sending { 0x435951 } else { 0xb7ebd7 },
        )
        .size(px(33.))
        .px_0()
        .flex_none()
        .bg(rgb(if sending { HOVER } else { ACCENT }));
        let send = if stopping {
            send
        } else if sending {
            send.on_click(cx.listener(|this, _, _, cx| {
                if let Some(id) = this.chat.clone() {
                    this.stop_chat(&id, cx);
                }
            }))
        } else if can_send {
            send.on_click(cx.listener(|this, _, _, cx| this.submit(false, cx)))
        } else {
            send.opacity(0.46)
        };
        let usage = self.thread().and_then(|thread| thread.usage);
        let context_control = button(
            "chat-context",
            usage.and_then(ContextUsage::percentage).map_or_else(
                || "Context usage".into(),
                |percent| format!("Context usage, {percent}% used"),
            ),
            context_ring(usage.and_then(ContextUsage::fraction).unwrap_or_default()),
        )
        .size(px(29.))
        .px_0()
        .aria_expanded(self.menu == Some(Menu::Context))
        .on_click(cx.listener(|this, _, _, cx| this.open_menu(Menu::Context, cx)));
        let controls = div()
            .flex()
            .items_center()
            .flex_none()
            .gap(px(5.))
            .child(context_control)
            .children(sending.then(|| {
                let queue = button("chat-queue", "Queue message (Enter)", "Queue ↵").h(px(28.));
                let steer = button(
                    "chat-steer",
                    "Steer active turn (Command-Enter)",
                    "Steer ⌘↵",
                )
                .h(px(28.));
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(if can_send {
                        queue.on_click(cx.listener(|this, _, _, cx| this.submit(false, cx)))
                    } else {
                        queue.opacity(0.52)
                    })
                    .child(if can_steer {
                        steer.on_click(cx.listener(|this, _, _, cx| this.submit(true, cx)))
                    } else {
                        steer.opacity(0.52)
                    })
            }))
            .child(send);
        let input_focused = self.input.focus_handle(cx).is_focused(window);
        let mut editor = div()
            .id("chat-composer")
            .relative()
            .w_full()
            .p(px(10.))
            .border_1()
            .border_color(rgb(if input_focused { 0x719585 } else { LINE_INPUT }))
            .rounded(px(12.))
            .bg(rgb(0x1c2825))
            .text_size(px(12.))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.add_images(
                    paths
                        .paths()
                        .iter()
                        .cloned()
                        .map(ImageInput::Path)
                        .collect(),
                    cx,
                );
            }))
            .drag_over::<ExternalPaths>(|style, _, _, _| style.border_color(rgb(ACCENT)));
        if !attachments.is_empty() {
            editor = editor.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(7.))
                    .px(px(3.))
                    .pb(px(6.))
                    .children(attachments.into_iter().map(|attachment| {
                        let id = attachment.id.clone();
                        let key = key.clone();
                        let preview = attachment.clone();
                        div()
                            .id(SharedString::from(attachment.id))
                            .relative()
                            .size(px(64.))
                            .rounded(px(6.))
                            .bg(rgb(RAIL))
                            .border_1()
                            .border_color(rgb(LINE_STRONG))
                            .overflow_hidden()
                            .child(
                                button(
                                    "preview-attachment",
                                    attachment.name.clone(),
                                    img(attachment.image)
                                        .size_full()
                                        .object_fit(ObjectFit::Contain),
                                )
                                .size_full()
                                .px_0()
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.preview =
                                            Some((preview.name.clone(), preview.image.clone()));
                                        window.focus(&this.preview_focus, cx);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                icon_button("remove-attachment", "Remove image", "x", TEXT)
                                    .absolute()
                                    .top(px(2.))
                                    .right(px(2.))
                                    .size(px(18.))
                                    .bg(rgb(CHROME))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.is_pending() {
                                            if let Some(draft) = this.drafts.get_mut(&key) {
                                                draft
                                                    .attachments
                                                    .retain(|attachment| attachment.id != id);
                                            }
                                            cx.notify();
                                        }
                                    })),
                            )
                    })),
            );
        }
        if reading
            || (!supports_images
                && self
                    .draft()
                    .is_some_and(|draft| !draft.attachments.is_empty()))
        {
            editor = editor.child(div().px(px(3.)).py(px(2.)).text_color(rgb(MUTED)).child(
                if reading {
                    "Reading images…"
                } else {
                    "Select a model that supports images."
                },
            ));
        }
        editor = editor
            .child(
                div()
                    .px(px(4.))
                    .pt(px(3.))
                    .pb(px(6.))
                    .text_size(px(13.))
                    .line_height(px(19.5))
                    .child(self.input.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(7.))
                    .child(options)
                    .child(controls),
            );
        let completion = !self.suggestions.options.is_empty();
        let dismissal =
            self.suggestions.trigger.is_some() || self.menu.is_some() || self.preview.is_some();
        self.input
            .update(cx, |input, _| input.set_suggestions(completion, dismissal));
        if input_focused && self.suggestions.trigger.is_some() && self.menu.is_none() {
            editor = editor.child(self.render_suggestions(cx));
        }
        if let Some(menu) = self.menu {
            editor = editor.child(self.render_menu(menu, usage, cx));
        }
        let left_note = if !online && profile_id.is_some() {
            button("chat-manage-account", "Manage account", "Manage account")
                .h(px(20.))
                .px_0()
                .text_color(rgb(ACCENT))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ConversationEvent::OpenAccounts)))
                .into_any_element()
        } else {
            div()
                .child(if mode == PermissionMode::Full {
                    "Full access enabled for all chats"
                } else if self.standalone {
                    "Codex works in Kraiven’s standalone folder."
                } else {
                    "Codex works in the project folder."
                })
                .into_any_element()
        };
        let note = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(3.))
            .px(px(3.))
            .pt(px(7.))
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(rgb(MUTED))
            .child(left_note)
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .children(plan.then(|| {
                        div()
                            .text_color(rgb(ACCENT))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Plan mode")
                    }))
                    .child(div().font_family(MONO).child("Shift + Enter"))
                    .child("for a new line"),
            );
        Some(outer.child(editor).child(note).into_any_element())
    }

    fn render_suggestions(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = match self
            .suggestions
            .trigger
            .as_ref()
            .map(|trigger| trigger.kind)
        {
            Some(Kind::File) => "Workspace files",
            Some(Kind::Skill) => "Codex skills",
            _ => "Codex commands",
        };
        let list = div()
            .id("composer-suggestions")
            .role(gpui::accesskit::Role::ListBox)
            .aria_label(label)
            .max_h(px(250.))
            .overflow_y_scroll()
            .track_scroll(&self.suggestions.scroll)
            .p(px(4.))
            .children(
                self.suggestions
                    .options
                    .iter()
                    .enumerate()
                    .map(|(index, option)| {
                        let (title, description) = match option {
                            Suggestion::File(path) => {
                                let name = path.rsplit('/').next().unwrap_or(path);
                                (name.to_owned(), (name != path).then(|| path.clone()))
                            }
                            Suggestion::Skill {
                                name, description, ..
                            } => (format!("${name}"), Some(description.clone())),
                            Suggestion::Command { name, description } => (
                                format!(
                                    "/{name}{}",
                                    if *name == "rename" { " <name>" } else { "" }
                                ),
                                Some((*description).to_owned()),
                            ),
                        };
                        div()
                            .id(("suggestion", index))
                            .role(gpui::accesskit::Role::ListBoxOption)
                            .rounded(px(6.))
                            .cursor_pointer()
                            .px(px(9.))
                            .py(px(4.))
                            .min_h(px(32.))
                            .when(index == self.suggestions.index, |element| {
                                element.bg(rgb(SELECTED))
                            })
                            .hover(|style| style.bg(rgb(SELECTED)))
                            .child(
                                div()
                                    .truncate()
                                    .text_color(rgb(ACCENT))
                                    .font_family(MONO)
                                    .child(title),
                            )
                            .children(description.map(|description| {
                                div().truncate().text_color(rgb(MUTED)).child(description)
                            }))
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                window.prevent_default()
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.suggestions.index = index;
                                this.apply_suggestion(false, cx);
                                this.focus(window, cx);
                            }))
                    }),
            );
        popover("composer-suggestions-popover")
            .left_0()
            .right_0()
            .bottom(relative(1.0))
            .mb(px(6.))
            .child(if self.suggestions.options.is_empty() {
                div()
                    .px(px(12.))
                    .py(px(10.))
                    .text_color(rgb(MUTED))
                    .child(self.suggestions.message.clone())
                    .into_any_element()
            } else {
                list.into_any_element()
            })
            .into_any_element()
    }

    fn render_menu(
        &self,
        menu: Menu,
        usage: Option<ContextUsage>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut popover = popover("composer-popover")
            .bottom(relative(1.0))
            .mb(px(6.))
            .w(px(250.))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.menu = None;
                    this.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        if menu == Menu::Context {
            popover = popover.right_0();
        } else {
            popover = popover.left(px(29.));
        }
        let settings = self.settings();
        match menu {
            Menu::Permission => {
                popover
                    .p(px(4.))
                    .children(
                        [
                            PermissionMode::Ask,
                            PermissionMode::Auto,
                            PermissionMode::Full,
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(index, mode)| {
                            menu_row(
                                ("permissions-mode", index),
                                permission_label(mode),
                                mode == self.data.permission_mode,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| this.permission(mode, window, cx),
                            ))
                        }),
                    )
                    .into_any_element()
            }
            Menu::Account => popover
                .p(px(4.))
                .children(
                    self.data
                        .accounts
                        .iter()
                        .enumerate()
                        .map(|(index, account)| {
                            let id = account.id.clone();
                            menu_row(
                                ("select-chat-account", index),
                                account.label.clone(),
                                self.profile_id() == Some(id.as_str()),
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.choose_account(id.clone(), cx);
                                    this.focus(window, cx);
                                },
                            ))
                        }),
                )
                .into_any_element(),
            Menu::Context => {
                let detail = usage.map_or_else(
                    || "A reading appears after Codex reports token usage for this chat.".into(),
                    |usage| {
                        let used = compact_number(usage.used);
                        match usage.limit.zip(usage.percentage()) {
                            Some((limit, percent)) => {
                                format!("{used} / {} tokens · {percent}%", compact_number(limit))
                            }
                            None => format!("{used} tokens used"),
                        }
                    },
                );
                popover
                    .p(px(10.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Context window"),
                    )
                    .child(div().text_color(rgb(MUTED)).child(detail))
                    .into_any_element()
            }
            Menu::Model | Menu::Effort | Menu::Tier => {
                let model = self.model(settings.model.as_deref());
                let selected = model.and_then(|model| model["model"].as_str());
                let model_results = self.visible_models(cx);
                let options = if menu == Menu::Effort {
                    let current = settings.effort.as_deref().or_else(|| {
                        model.and_then(|model| model["defaultReasoningEffort"].as_str())
                    });
                    model
                        .map_or(&[][..], |model| values(&model["supportedReasoningEfforts"]))
                        .iter()
                        .filter_map(|entry| {
                            entry["reasoningEffort"]
                                .as_str()
                                .map(|id| (id.to_owned(), effort_label(id), current == Some(id)))
                        })
                        .collect::<Vec<_>>()
                } else if menu == Menu::Tier {
                    let current = settings
                        .service_tier
                        .as_deref()
                        .or_else(|| model.and_then(|model| model["defaultServiceTier"].as_str()))
                        .unwrap_or("default");
                    std::iter::once(("default".into(), "Standard".into(), current == "default"))
                        .chain(
                            model
                                .map_or(&[][..], |model| values(&model["serviceTiers"]))
                                .iter()
                                .filter_map(|entry| {
                                    let id = entry["id"].as_str().filter(|id| *id != "default")?;
                                    Some((
                                        id.into(),
                                        string(&entry["name"]).to_owned(),
                                        current == id,
                                    ))
                                }),
                        )
                        .collect()
                } else {
                    model_results
                        .filter_map(|entry| {
                            let id = entry["model"].as_str()?;
                            Some((
                                id.into(),
                                entry["displayName"].as_str().unwrap_or(id).to_owned(),
                                selected == Some(id),
                            ))
                        })
                        .collect()
                };
                let search = div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .px(px(9.))
                    .py(px(5.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(icon("search", 15., MUTED))
                    .child(div().flex_1().min_w_0().child(self.model_search.clone()))
                    .child(
                        icon_button("close-model-picker", "Close model picker", "x", MUTED)
                            .size(px(23.))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.menu = None;
                                this.focus(window, cx);
                                cx.notify();
                            })),
                    );
                let header = if menu == Menu::Model {
                    search.into_any_element()
                } else {
                    menu_row(
                        "back-model-select",
                        if menu == Menu::Effort {
                            "‹  Reasoning"
                        } else {
                            "‹  Speed"
                        },
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = Some(Menu::Model);
                        cx.notify();
                    }))
                    .into_any_element()
                };
                let empty = options.is_empty();
                let list = div()
                    .id("model-picker-models")
                    .p(px(4.))
                    .max_h(px(255.))
                    .overflow_y_scroll()
                    .children(options.into_iter().enumerate().map(
                        |(index, (id, label, active))| {
                            menu_row(("model-option", index), label, active)
                                .when(menu == Menu::Model && index == self.model_index, |row| {
                                    row.bg(rgb(HOVER))
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if menu == Menu::Model {
                                        this.choose_model(id.clone(), cx);
                                    } else {
                                        let mut settings = this.settings();
                                        if menu == Menu::Effort {
                                            settings.effort = Some(id.clone());
                                        } else {
                                            settings.service_tier =
                                                (id != "default").then(|| id.clone());
                                        }
                                        this.model_settings.insert(this.model_key(), settings);
                                        this.menu = Some(Menu::Model);
                                        cx.notify();
                                    }
                                }))
                        },
                    ))
                    .children(empty.then(|| {
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .text_color(rgb(MUTED))
                            .child("No matching models.")
                    }));
                let footer = model.filter(|_| menu == Menu::Model).map(|model| {
                    let reasoning = !values(&model["supportedReasoningEfforts"]).is_empty();
                    let speed = !values(&model["serviceTiers"]).is_empty();
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .p(px(4.))
                        .children(reasoning.then(|| {
                            button(
                                "reasoning-picker",
                                "Choose reasoning effort",
                                format!(
                                    "Reasoning  {}",
                                    settings
                                        .effort
                                        .as_deref()
                                        .or_else(|| model["defaultReasoningEffort"].as_str())
                                        .map(effort_label)
                                        .unwrap_or_default()
                                ),
                            )
                            .h(px(27.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.menu = Some(Menu::Effort);
                                cx.notify();
                            }))
                        }))
                        .children(speed.then(|| {
                            button("tier-picker", "Choose model speed", "Speed")
                                .h(px(27.))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.menu = Some(Menu::Tier);
                                    cx.notify();
                                }))
                        }))
                });
                popover
                    .w(px(310.))
                    .child(header)
                    .child(list)
                    .children(footer)
                    .into_any_element()
            }
        }
    }

    pub(super) fn render_preview(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (name, image) = self.preview.clone()?;
        Some(
            div()
                .id("image-preview-overlay")
                .track_focus(&self.preview_focus)
                .absolute()
                .inset_0()
                .bg(rgba(0x0b1210e6))
                .p(px(16.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .role(gpui::accesskit::Role::Dialog)
                .aria_label(name.clone())
                .child(
                    icon_button("close-image-preview", "Close image preview", "x", TEXT)
                        .absolute()
                        .right(px(12.))
                        .top(px(12.))
                        .bg(rgb(CONTROL))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.preview = None;
                            this.focus(window, cx);
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .px(px(28.))
                        .child(img(image).size_full().object_fit(ObjectFit::Contain)),
                )
                .child(div().text_color(rgb(MUTED)).child(name))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        this.preview = None;
                        this.focus(window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .into_any_element(),
        )
    }
}

fn context_ring(fraction: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let outer_radius = bounds.size.width / 2.;
            let width = px(2.);
            window.paint_quad(quad(
                bounds,
                outer_radius,
                transparent_black(),
                width,
                rgb(if fraction >= 1. { ACCENT } else { LINE_INPUT }),
                BorderStyle::default(),
            ));
            if fraction <= 0. || fraction >= 1. {
                return;
            }
            let center = bounds.center();
            let radius = outer_radius - width / 2.;
            let (sin, cos) = (fraction * std::f32::consts::TAU).sin_cos();
            let mut arc = PathBuilder::stroke(width);
            arc.move_to(center - point(px(0.), radius));
            arc.arc_to(
                point(radius, radius),
                px(0.),
                fraction > 0.5,
                true,
                center + point(radius * sin, -radius * cos),
            );
            if let Ok(path) = arc.build() {
                window.paint_path(path, rgb(ACCENT));
            }
        },
    )
    .size(px(14.))
}

fn popover(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .bg(rgb(PANEL))
        .border_1()
        .border_color(rgb(LINE_STRONG))
        .rounded(px(10.))
        .shadow_lg()
        .text_color(rgb(TEXT))
        .text_size(px(12.))
        .line_height(px(17.))
}

fn menu_row(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    let title = title.into();
    button(
        id,
        title.clone(),
        div()
            .flex()
            .w_full()
            .justify_between()
            .items_center()
            .gap(px(8.))
            .child(div().min_w_0().truncate().child(title))
            .children(selected.then(|| icon("check", 14., ACCENT))),
    )
    .w_full()
    .h(px(31.))
    .justify_start()
    .text_color(rgb(if selected { ACCENT } else { TEXT }))
}

fn effort_label(effort: &str) -> String {
    match effort {
        "xhigh" => "Extra high".into(),
        "xhigher" => "Extra higher".into(),
        _ => {
            let mut chars = effort.chars();
            chars
                .next()
                .into_iter()
                .flat_map(char::to_uppercase)
                .collect::<String>()
                + &chars.as_str().replace('_', " ")
        }
    }
}

fn permission_label(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Ask => "Ask for approval",
        PermissionMode::Auto => "Approve for me",
        PermissionMode::Full => "Full access",
    }
}

fn permission_icon(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Ask => "shield",
        PermissionMode::Auto => "shield-check",
        PermissionMode::Full => "shield-alert",
    }
}

fn compact_number(value: u64) -> String {
    if value >= 1_000_000 {
        format!("{:.1}m", value as f64 / 1_000_000.)
    } else if value >= 1_000 {
        format!("{:.1}k", value as f64 / 1_000.)
    } else {
        value.to_string()
    }
}
