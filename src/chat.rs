mod composer;
mod images;
pub mod input;
mod markdown;
mod queue;
mod thread;
mod timeline;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use gpui::{prelude::*, *};
use kraiven_core::{
    AppState,
    codex::{Action, CollaborationMode, SkillMention, ThreadCommand},
    codex_action,
    store::{Chat, Data, ModelSettings, PermissionMode},
};
use serde_json::{Value, json};

use self::{
    composer::{Menu, SuggestionState, command, mentioned_skills},
    images::{Attachment, ImageInput},
    input::{InputEvent, InputMode, TextInput},
    thread::{ContextUsage, StopState, Thread, string, values},
};
use crate::{prefs::Prefs, ui::*};

pub enum ConversationEvent {
    ChatSelected(String),
    WorkspaceChanged,
    OpenFile {
        path: String,
        line: Option<usize>,
        column: Option<usize>,
    },
    OpenAccounts,
    ShowArchives,
    NewStandalone,
    NewChat,
    AddProject,
    ActivityChanged,
    FilesChanged,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChatActivity {
    Working,
    Attention,
    Unread,
}

impl EventEmitter<ConversationEvent> for Conversation {}

#[derive(Default)]
struct Draft {
    text: String,
    attachments: Vec<Attachment>,
    skill_paths: HashMap<String, String>,
    plan: Option<bool>,
    reading_images: bool,
}

pub struct Conversation {
    state: Arc<AppState>,
    prefs: Arc<Prefs>,
    data: Data,
    project: Option<String>,
    chat: Option<String>,
    standalone: bool,
    folder: Option<(String, PathBuf)>,
    visible: bool,
    window_active: bool,
    focus: FocusHandle,
    preview_focus: FocusHandle,
    model_index: usize,
    drafts: HashMap<String, Draft>,
    input: Entity<TextInput>,
    model_search: Entity<TextInput>,
    threads: HashMap<String, Thread>,
    timeline: ScrollHandle,
    follow: bool,
    pending: HashSet<String>,
    unread: HashSet<String>,
    completed: HashSet<(String, String)>,
    online: HashMap<String, bool>,
    refreshing_accounts: HashSet<String>,
    catalog: HashMap<String, Vec<Value>>,
    requesting_catalog: HashSet<String>,
    model_settings: HashMap<String, ModelSettings>,
    account_choice: Option<String>,
    menu: Option<Menu>,
    suggestions: SuggestionState,
    skill_catalog: HashMap<(Option<String>, String), Result<Vec<Value>, String>>,
    open_sections: HashSet<String>,
    selections: HashMap<String, Entity<TextInput>>,
    answers: HashMap<String, Entity<TextInput>>,
    choices: HashMap<String, String>,
    approving: HashSet<String>,
    image_cache: HashMap<u64, Result<Arc<Image>, String>>,
    loading_images: HashSet<u64>,
    preview: Option<(String, Arc<Image>)>,
    error: Option<String>,
}

impl Conversation {
    pub fn new(state: Arc<AppState>, prefs: Arc<Prefs>, cx: &mut Context<Self>) -> Self {
        let data = state.store.snapshot();
        let unread = prefs
            .get("kraiven-unread-chats")
            .and_then(|value| serde_json::from_str(&value).ok())
            .unwrap_or_default();
        let input = cx.new(|cx| {
            let mut input = TextInput::new(
                InputMode::Composer,
                "Connect an account to send messages…",
                cx,
            );
            input.set_label("Message to Codex", cx);
            input
        });
        let model_search = cx.new(|cx| TextInput::new(InputMode::Picker, "Search models", cx));
        cx.subscribe(&input, |this, _, event, cx| this.input_event(event, cx))
            .detach();
        cx.subscribe(&model_search, |this, _, event, cx| {
            this.model_input_event(event, cx)
        })
        .detach();

        let mut events = state.subscribe_codex();
        cx.spawn(async move |entity, cx| {
            while let Some(event) = events.recv().await {
                if entity
                    .update(cx, |this, cx| this.receive(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |entity, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if entity
                    .update(cx, |this, cx| {
                        if this.thread().is_some_and(|thread| thread.active.is_some())
                            && this.visible
                        {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        let mut conversation = Self {
            state,
            prefs,
            data,
            project: None,
            chat: None,
            standalone: false,
            folder: None,
            visible: true,
            window_active: false,
            focus: cx.focus_handle(),
            preview_focus: cx.focus_handle(),
            model_index: 0,
            drafts: HashMap::new(),
            input,
            model_search,
            threads: HashMap::new(),
            timeline: ScrollHandle::new(),
            follow: true,
            pending: HashSet::new(),
            unread,
            completed: HashSet::new(),
            online: HashMap::new(),
            refreshing_accounts: HashSet::new(),
            catalog: HashMap::new(),
            requesting_catalog: HashSet::new(),
            model_settings: HashMap::new(),
            account_choice: None,
            menu: None,
            suggestions: Default::default(),
            skill_catalog: HashMap::new(),
            open_sections: HashSet::new(),
            selections: HashMap::new(),
            answers: HashMap::new(),
            choices: HashMap::new(),
            approving: HashSet::new(),
            image_cache: HashMap::new(),
            loading_images: HashSet::new(),
            preview: None,
            error: None,
        };
        conversation.refresh(cx);
        conversation
    }

    pub fn set_scope(
        &mut self,
        project: Option<String>,
        chat: Option<String>,
        standalone: bool,
        cx: &mut Context<Self>,
    ) {
        if self.project == project && self.chat == chat && self.standalone == standalone {
            return;
        }
        let previous_chat = self.chat.clone();
        let changed_folder = self.project != project || self.standalone != standalone;
        self.project = project;
        self.standalone = standalone;
        self.chat = chat;
        if changed_folder || previous_chat != self.chat {
            self.account_choice = None;
        }
        self.menu = None;
        self.preview = None;
        self.suggestions = Default::default();
        self.error = None;
        self.follow = true;
        self.timeline.set_offset(point(px(0.), px(0.)));
        self.selections.clear();
        self.sync_input(cx);
        self.refresh(cx);
        self.mark_read(cx);
        if let Some(chat) = self.chat.clone() {
            if let Some(usage) = self
                .prefs
                .get(&format!("kraiven-context:{chat}"))
                .and_then(|value| serde_json::from_str(&value).ok())
            {
                self.threads
                    .entry(chat.clone())
                    .or_default()
                    .usage
                    .get_or_insert(usage);
            }
            self.load_history(chat, cx);
        }
        cx.notify();
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.mark_read(cx);
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let old_scope = self.folder.as_ref().map(|(_, path)| path.clone());
        self.data = self.state.store.snapshot();
        self.folder = self
            .project
            .as_ref()
            .and_then(|id| self.data.projects.iter().find(|entry| &entry.id == id))
            .map(|entry| (entry.name.clone(), entry.path.clone()));
        if self.standalone && self.folder.is_none() {
            match self.state.store.workspace_dir(None) {
                Ok(path) => self.folder = Some(("Standalone chats".into(), path)),
                Err(error) => self.error = Some(error),
            }
        }
        if old_scope != self.folder.as_ref().map(|(_, path)| path.clone()) {
            self.suggestions = Default::default();
        }
        let accounts = self
            .data
            .accounts
            .iter()
            .filter(|account| !self.online.contains_key(&account.id))
            .map(|account| account.id.clone())
            .collect::<Vec<_>>();
        for id in accounts {
            self.check_account(id, cx);
        }
        self.refresh_model_catalog(cx);
        self.sync_placeholder(cx);
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.input.focus_handle(cx), cx);
    }

    pub(crate) fn last_diff(&self) -> Option<&str> {
        self.thread()?
            .turns
            .last()
            .map(|turn| turn.diff.as_str())
            .filter(|diff| !diff.is_empty())
    }

    pub(crate) fn active_account(&self) -> Option<&str> {
        self.profile_id()
            .filter(|id| self.online.get(*id) == Some(&true))
    }

    pub fn activity(&self, chat_id: &str) -> Option<ChatActivity> {
        let thread = self.threads.get(chat_id);
        if thread.is_some_and(|thread| !thread.approvals.is_empty()) {
            return Some(ChatActivity::Attention);
        }
        if self.pending.contains(chat_id)
            || thread.is_some_and(|thread| thread.active.is_some() || thread.queued.is_some())
        {
            return Some(ChatActivity::Working);
        }
        self.unread
            .contains(chat_id)
            .then_some(ChatActivity::Unread)
    }

    pub(crate) fn project_busy(&self, id: &str) -> bool {
        self.pending.contains(&format!("new-{id}"))
            || self
                .data
                .chats
                .iter()
                .filter(|chat| chat.project_id.as_deref() == Some(id))
                .any(|chat| {
                    matches!(
                        self.activity(&chat.id),
                        Some(ChatActivity::Working | ChatActivity::Attention)
                    )
                })
    }

    pub(crate) fn account_default_changed(
        &mut self,
        project_id: Option<&str>,
        group_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let project = self
            .project
            .as_ref()
            .and_then(|id| self.data.projects.iter().find(|entry| &entry.id == id));
        if project_id.is_some_and(|id| self.project.as_deref() == Some(id))
            || group_id
                .is_some_and(|id| project.and_then(|entry| entry.group_id.as_deref()) == Some(id))
        {
            self.account_choice = None;
            self.refresh(cx);
        }
    }

    fn key(&self) -> String {
        self.chat.clone().unwrap_or_else(|| {
            format!(
                "new-{}",
                self.project
                    .as_deref()
                    .unwrap_or(if self.standalone { "standalone" } else { "" })
            )
        })
    }

    fn model_key(&self) -> String {
        self.chat.clone().unwrap_or_else(|| {
            format!(
                "draft:{}:{}",
                self.key(),
                self.profile_id().unwrap_or_default()
            )
        })
    }

    fn draft(&self) -> Option<&Draft> {
        self.drafts.get(&self.key())
    }
    fn thread(&self) -> Option<&Thread> {
        self.chat.as_ref().and_then(|id| self.threads.get(id))
    }
    fn chat_data(&self) -> Option<&Chat> {
        self.chat
            .as_ref()
            .and_then(|id| self.data.chats.iter().find(|entry| &entry.id == id))
    }
    fn archived(&self) -> bool {
        self.chat_data().is_some_and(|chat| chat.archived)
    }
    fn is_pending(&self) -> bool {
        self.pending.contains(&self.key())
    }
    fn busy(&self) -> bool {
        self.is_pending()
            || self
                .thread()
                .is_some_and(|thread| thread.active.is_some() || thread.queued.is_some())
    }

    fn profile_id(&self) -> Option<&str> {
        if let Some(chat) = self.chat_data() {
            return Some(&chat.account_id);
        }
        let project = self
            .project
            .as_ref()
            .and_then(|id| self.data.projects.iter().find(|entry| &entry.id == id));
        let group = project
            .and_then(|project| project.group_id.as_ref())
            .and_then(|id| {
                self.data
                    .project_groups
                    .iter()
                    .find(|entry| &entry.id == id)
            });
        let default = project.and_then(|project| {
            if project
                .inherit_account
                .unwrap_or(project.default_account.is_none())
            {
                group.and_then(|group| group.default_account.as_deref())
            } else {
                project.default_account.as_deref()
            }
        });
        self.account_choice.as_deref().or(default).or_else(|| {
            self.data
                .accounts
                .iter()
                .find(|account| self.online.get(&account.id) == Some(&true))
                .or_else(|| self.data.accounts.first())
                .map(|account| account.id.as_str())
        })
    }

    fn is_online(&self) -> bool {
        self.profile_id()
            .is_some_and(|id| self.online.get(id) == Some(&true))
    }

    fn models(&self) -> &[Value] {
        self.profile_id()
            .and_then(|id| self.catalog.get(id))
            .map_or(&[], Vec::as_slice)
    }

    fn model(&self, model: Option<&str>) -> Option<&Value> {
        if let Some(model) = model {
            self.models().iter().find(|entry| entry["model"] == model)
        } else {
            self.models()
                .iter()
                .find(|entry| entry["isDefault"] == true)
                .or_else(|| self.models().first())
        }
    }

    fn settings(&self) -> ModelSettings {
        if let Some(settings) = self.model_settings.get(&self.model_key()) {
            return settings.clone();
        }
        if let Some(chat) = self.chat_data() {
            return chat.settings.clone();
        }
        let Some(project) = self
            .project
            .as_ref()
            .and_then(|id| self.data.projects.iter().find(|entry| &entry.id == id))
        else {
            return ModelSettings::default();
        };
        let group = project.group_id.as_ref().and_then(|id| {
            self.data
                .project_groups
                .iter()
                .find(|entry| &entry.id == id)
        });
        let mut model = if project
            .inherit_model
            .unwrap_or(project.default_model.is_none())
        {
            group.and_then(|group| group.default_model.clone())
        } else {
            project.default_model.clone()
        };
        let mut effort = if project
            .inherit_effort
            .unwrap_or(project.default_effort.is_none())
        {
            group.and_then(|group| group.default_effort.clone())
        } else {
            project.default_effort.clone()
        };
        if !self.models().is_empty() {
            let resolved = self.model(model.as_deref());
            if resolved.is_none() {
                model = None;
            }
            if !resolved.is_some_and(|entry| {
                values(&entry["supportedReasoningEfforts"])
                    .iter()
                    .any(|option| option["reasoningEffort"].as_str() == effort.as_deref())
            }) {
                effort = None;
            }
        }
        ModelSettings {
            model,
            effort,
            service_tier: None,
        }
    }

    fn permits_images(&self) -> bool {
        self.model(self.settings().model.as_deref())
            .and_then(|model| model["inputModalities"].as_array())
            .is_none_or(|modalities| modalities.iter().any(|mode| mode == "image"))
    }

    fn sync_input(&self, cx: &mut Context<Self>) {
        let value = self.draft().map_or("", |draft| draft.text.as_str());
        self.input
            .update(cx, |input, cx| input.set_value(value, cx));
    }

    fn sync_placeholder(&self, cx: &mut Context<Self>) {
        let placeholder = if self.is_online() {
            "Message Codex. Use @ for files, $ for skills or / for commands."
        } else {
            "Connect an account to send messages…"
        };
        self.input
            .update(cx, |input, cx| input.set_placeholder(placeholder, cx));
    }

    fn input_event(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        match event {
            InputEvent::Changed => {
                let key = self.key();
                let input = self.input.read(cx);
                let draft = self.drafts.entry(key).or_default();
                draft.text = input.value().to_owned();
                let names = mentioned_skills(&draft.text);
                if !input.is_composing() {
                    draft.skill_paths.retain(|name, _| names.contains(name));
                }
                self.update_suggestions(cx);
            }
            InputEvent::SelectionChanged => self.update_suggestions(cx),
            InputEvent::Submit => {
                if !self.apply_suggestion(false, cx) {
                    self.submit(false, cx);
                }
            }
            InputEvent::Steer => self.submit(true, cx),
            InputEvent::Previous | InputEvent::Next => {
                let direction = if matches!(event, InputEvent::Previous) {
                    -1
                } else {
                    1
                };
                if !self.suggestions.navigate(direction) {
                    self.input
                        .update(cx, |input, cx| input.move_vertical(direction, false, cx));
                }
            }
            InputEvent::Complete => {
                self.apply_suggestion(true, cx);
            }
            InputEvent::Dismiss => self.dismiss_or_stop(cx),
            InputEvent::PasteImages(images) => self.add_images(
                images.iter().cloned().map(ImageInput::Clipboard).collect(),
                cx,
            ),
            InputEvent::Link(target) => self.open_link(target, cx),
        }
        cx.notify();
    }

    fn set_input(&mut self, text: String, caret: Option<usize>, cx: &mut Context<Self>) {
        self.drafts.entry(self.key()).or_default().text = text.clone();
        self.input.update(cx, |input, cx| {
            input.set_value(text, cx);
            if let Some(caret) = caret {
                input.set_caret(caret, cx);
            }
        });
        self.update_suggestions(cx);
    }

    fn report(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }

    fn check_account(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.refreshing_accounts.insert(id.clone()) {
            return;
        }
        let state = self.state.clone();
        cx.spawn(async move |entity, cx| {
            let result = codex_action(
                &state,
                Action::Account {
                    account_id: id.clone(),
                },
            )
            .await;
            let _ = entity.update(cx, |this, cx| {
                this.refreshing_accounts.remove(&id);
                this.online
                    .insert(id, result.is_ok_and(|value| !value.is_null()));
                this.refresh_model_catalog(cx);
                this.sync_placeholder(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_model_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.profile_id().map(str::to_owned) else {
            return;
        };
        if !self.is_online()
            || self.catalog.contains_key(&id)
            || !self.requesting_catalog.insert(id.clone())
        {
            return;
        }
        let state = self.state.clone();
        cx.spawn(async move |entity, cx| {
            let result = codex_action(
                &state,
                Action::Models {
                    account_id: id.clone(),
                },
            )
            .await;
            let _ = entity.update(cx, |this, cx| {
                this.requesting_catalog.remove(&id);
                match result {
                    Ok(value) => {
                        this.catalog.insert(id, values(&value["data"]).to_vec());
                    }
                    Err(error) if this.profile_id() == Some(id.as_str()) => this.report(error, cx),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_history(&mut self, id: String, cx: &mut Context<Self>) {
        let thread = self.threads.entry(id.clone()).or_default();
        if thread.loaded || thread.loading {
            return;
        }
        thread.loading = true;
        thread.history_error = None;
        let state = self.state.clone();
        cx.spawn(async move |entity, cx| {
            let result = codex_action(
                &state,
                Action::ReadChat {
                    chat_id: id.clone(),
                },
            )
            .await;
            let _ = entity.update(cx, |this, cx| {
                let thread = this.threads.entry(id.clone()).or_default();
                thread.loading = false;
                match result {
                    Ok(value) => thread.hydrate(&value),
                    Err(error) => thread.history_error = Some(error),
                }
                if this.chat.as_ref() == Some(&id) {
                    this.timeline.scroll_to_bottom();
                }
                cx.emit(ConversationEvent::ActivityChanged);
                cx.notify();
            });
        })
        .detach();
    }

    fn save_unread(&self) {
        if let Ok(value) = serde_json::to_string(&self.unread) {
            let _ = self.prefs.set("kraiven-unread-chats", value);
        }
    }

    fn mark_read(&mut self, cx: &mut Context<Self>) {
        if self.visible
            && self.window_active
            && self.chat.as_ref().is_some_and(|id| self.unread.remove(id))
        {
            self.save_unread();
            cx.emit(ConversationEvent::ActivityChanged);
        }
    }

    fn receive(&mut self, event: Value, cx: &mut Context<Self>) {
        let method = string(&event["method"]);
        let account = string(&event["accountId"]);
        let params = &event["params"];
        match method {
            "account/login/completed" if params["success"] == true => {
                self.check_account(account.to_owned(), cx)
            }
            "account/updated" => self.check_account(account.to_owned(), cx),
            "connection/closed" => {
                self.online.insert(account.to_owned(), false);
                self.catalog.remove(account);
                self.skill_catalog
                    .retain(|(_, profile), _| profile != account);
                for chat in self
                    .data
                    .chats
                    .iter()
                    .filter(|chat| chat.account_id == account)
                {
                    if let Some(thread) = self.threads.get_mut(&chat.id)
                        && (thread.active.is_some() || !thread.approvals.is_empty()
                            || !thread.follow_ups.is_empty())
                    {
                        thread.disconnect();
                    }
                }
                self.sync_placeholder(cx);
                cx.emit(ConversationEvent::ActivityChanged);
                cx.notify();
            }
            _ => {}
        }
        let Some(id) = params["threadId"].as_str() else {
            if method == "serverRequest/resolved" && !params["requestId"].is_null() {
                for thread in self.threads.values_mut() {
                    thread.resolve(&params["requestId"], &event["accountId"]);
                }
                cx.emit(ConversationEvent::ActivityChanged);
                cx.notify();
            }
            return;
        };
        if method == "thread/tokenUsage/updated" {
            let usage = &params["tokenUsage"];
            if let Some(used) = usage["last"]["totalTokens"].as_u64() {
                let value = ContextUsage {
                    used,
                    limit: usage["modelContextWindow"]
                        .as_u64()
                        .filter(|limit| *limit > 0),
                };
                self.threads.entry(id.to_owned()).or_default().usage = Some(value);
                if let Ok(value) = serde_json::to_string(&value) {
                    let _ = self.prefs.set(&format!("kraiven-context:{id}"), value);
                }
                if self.chat.as_deref() == Some(id) {
                    cx.notify();
                }
            }
            return;
        }
        self.threads
            .entry(id.to_owned())
            .or_default()
            .receive(&event);
        let active = self.chat.as_deref() == Some(id);
        if method == "turn/started"
            && self.threads[id].stop == StopState::WhenStarted
        {
            self.stop_chat(id, cx);
        }
        if method == "turn/completed" {
            let turn = &params["turn"];
            let status = string(&turn["status"]);
            if matches!(status, "completed" | "failed")
                && self
                    .completed
                    .insert((id.to_owned(), string(&turn["id"]).to_owned()))
                && !(active && self.visible && self.window_active)
            {
                self.unread.insert(id.to_owned());
                self.save_unread();
            }
            self.dispatch_follow_up(id, cx);
        }
        if method == "turn/completed"
            || (method == "item/completed" && params["item"]["type"] == "fileChange")
        {
            cx.emit(ConversationEvent::FilesChanged);
        }
        if matches!(
            method,
            "turn/started" | "turn/completed" | "serverRequest/resolved"
        ) || !event["requestId"].is_null()
        {
            cx.emit(ConversationEvent::ActivityChanged);
        }
        if active {
            if self.follow {
                self.timeline.scroll_to_bottom();
            }
            cx.notify();
        }
    }

    fn add_images(&mut self, images: Vec<ImageInput>, cx: &mut Context<Self>) {
        if images.is_empty() || self.is_pending() || self.archived() || self.folder.is_none() {
            return;
        }
        let key = self.key();
        let draft = self.drafts.entry(key.clone()).or_default();
        if draft.reading_images {
            return;
        }
        draft.reading_images = true;
        let count = draft.attachments.len();
        let size = draft
            .attachments
            .iter()
            .map(|item| item.image.bytes.len())
            .sum();
        cx.spawn(async move |entity, cx| {
            let (images, error) = cx
                .background_executor()
                .spawn(async move { images::attachments(images, count, size) })
                .await;
            let _ = entity.update(cx, |this, cx| {
                let draft = this.drafts.entry(key.clone()).or_default();
                draft.attachments.extend(images);
                draft.reading_images = false;
                if let Some(error) = error
                    && this.key() == key
                {
                    this.report(error, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn submit(&mut self, steer: bool, cx: &mut Context<Self>) {
        let running = self.turn_running();
        if self.folder.is_none()
            || self.archived()
            || (self.is_pending() && (!running || steer))
            || self.draft().is_some_and(|draft| draft.reading_images)
        {
            return;
        }
        let key = self.key();
        let value = self
            .draft()
            .map_or(String::new(), |draft| draft.text.trim().to_owned());
        if !running && let Some((name, argument)) = command(&value) {
            self.run_command(name, argument, cx);
            return;
        }
        let draft = self.drafts.entry(key.clone()).or_default();
        let attachments = draft.attachments.clone();
        let mentions = mentioned_skills(&value);
        let skills: Vec<SkillMention> = serde_json::from_value(json!(
            mentions
                .into_iter()
                .map(|name| json!({"name": name, "path": draft.skill_paths.get(&name)}))
                .collect::<Vec<_>>()
        ))
        .unwrap_or_default();
        if (value.is_empty() && attachments.is_empty())
            || !self.is_online()
            || (!attachments.is_empty() && !self.permits_images())
            || (self.chat.is_some() && self.thread().is_none_or(|thread| !thread.loaded))
        {
            return;
        }
        self.error = None;
        self.suggestions.dismiss();
        let message = Message {
            id: uuid::Uuid::new_v4(),
            text: self.drafts[&key].text.clone(),
            attachments,
            skills,
            plan: self.drafts[&key].plan,
        };
        let target = if running {
            if steer {
                let Some(thread) = self
                    .thread()
                    .filter(|thread| thread.stop == StopState::Idle)
                else {
                    return;
                };
                let Some(turn_id) = &thread.active else {
                    return;
                };
                SendTarget::Steer(turn_id.clone())
            } else {
                self.clear_submitted_draft(&key, &message, cx);
                self.threads
                    .get_mut(&key)
                    .unwrap()
                    .follow_ups
                    .push_back(message);
                if self.follow {
                    self.timeline.scroll_to_bottom();
                }
                cx.notify();
                return;
            }
        } else {
            SendTarget::Start
        };
        self.start_operation(key, Operation::Send { message, target }, cx);
    }

    fn run_command(&mut self, name: &'static str, argument: String, cx: &mut Context<Self>) {
        if self
            .draft()
            .is_some_and(|draft| !draft.attachments.is_empty())
        {
            self.report(
                "Remove the attached images before running a slash command.".into(),
                cx,
            );
            return;
        }
        if !argument.is_empty() && !matches!(name, "review" | "rename") {
            self.report(format!("/{name} takes no arguments."), cx);
            return;
        }
        let key = self.key();
        match name {
            "skills" if self.is_online() => self.set_input("$".to_owned(), Some(1), cx),
            "model" if !self.models().is_empty() => {
                self.set_input(String::new(), None, cx);
                self.open_menu(Menu::Model, cx);
            }
            "skills" | "model" => self.report(
                if self.is_online() {
                    "The model catalog is unavailable. Try again once it has loaded.".into()
                } else {
                    "Connect a Codex account to use this command.".into()
                },
                cx,
            ),
            "new" => {
                self.drafts.remove(&key);
                self.sync_input(cx);
                self.suggestions.dismiss();
                cx.emit(ConversationEvent::NewChat);
            }
            "rename" => {
                let Some(id) = self.chat.clone().filter(|_| !argument.is_empty()) else {
                    self.report(
                        "Use /rename followed by a new name in an existing chat.".into(),
                        cx,
                    );
                    return;
                };
                let state = self.state.clone();
                self.pending.insert(key.clone());
                cx.spawn(async move |entity, cx| {
                    let result = kraiven_core::update_chat(&state, id, Some(argument), None).await;
                    let _ = entity.update(cx, |this, cx| {
                        this.pending.remove(&key);
                        match result {
                            Ok(_) => {
                                this.drafts.entry(key.clone()).or_default().text.clear();
                                if key == this.key() {
                                    this.sync_input(cx);
                                }
                                this.refresh(cx);
                                cx.emit(ConversationEvent::WorkspaceChanged);
                            }
                            Err(error) => this.report(error, cx),
                        }
                    });
                })
                .detach();
            }
            _ if !self.is_online() => {
                self.report("Connect a Codex account to use this command.".into(), cx)
            }
            "plan" => {
                let draft = self.drafts.entry(key).or_default();
                draft.plan = Some(!draft.plan.unwrap_or(false));
                self.set_input(String::new(), None, cx);
            }
            "compact" | "fork" if self.chat.is_none() => {
                self.report(format!("/{name} requires an existing chat."), cx)
            }
            _ if self.chat.is_some() && self.thread().is_none_or(|thread| !thread.loaded) => {
                self.report("Load the chat before running commands.".into(), cx)
            }
            "compact" | "review" | "fork" => {
                let command = match name {
                    "compact" => ThreadCommand::Compact,
                    "review" => ThreadCommand::Review,
                    _ => ThreadCommand::Fork,
                };
                self.start_operation(key, Operation::Command { command, argument }, cx);
            }
            _ => {}
        }
    }

    fn turn_running(&self) -> bool {
        self.thread()
            .is_some_and(|thread| thread.active.is_some() || thread.queued.is_some())
    }

    fn clear_submitted_draft(&mut self, key: &str, message: &Message, cx: &mut Context<Self>) {
        let draft = self.drafts.entry(key.to_owned()).or_default();
        if draft.text == message.text {
            draft.text.clear();
        }
        draft.attachments.retain(|attachment| {
            !message
                .attachments
                .iter()
                .any(|sent| sent.id == attachment.id)
        });
        if self.key() == key {
            self.sync_input(cx);
        }
    }

    fn dispatch_follow_up(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.pending.contains(id)
            || !self.data.chats.iter().any(|chat| {
                chat.id == id && !chat.archived && self.online.get(&chat.account_id) == Some(&true)
            })
        {
            return;
        }
        let Some(thread) = self.threads.get_mut(id) else {
            return;
        };
        if thread.active.is_some()
            || thread.queued.is_some()
            || thread.queue_paused
            || thread.queue_edit.is_some()
            || thread.stop != StopState::Idle
        {
            return;
        }
        if let Some(message) = thread.follow_ups.pop_front() {
            self.start_operation(
                id.to_owned(),
                Operation::Send {
                    message,
                    target: SendTarget::FollowUp,
                },
                cx,
            );
        }
    }

    fn start_operation(&mut self, key: String, operation: Operation, cx: &mut Context<Self>) {
        let queued_now = match &operation {
            Operation::Send {
                message,
                target: SendTarget::QueuedNow(_),
            } => Some(message.id),
            _ => None,
        };
        let follow_up = matches!(
            &operation,
            Operation::Send {
                target: SendTarget::FollowUp,
                ..
            }
        );
        let (existing, account_id, project_id, settings, explicit_settings) = if follow_up {
            let chat = self.data.chats.iter().find(|chat| chat.id == key).unwrap();
            (
                Some(key.clone()),
                chat.account_id.clone(),
                chat.project_id.clone(),
                chat.settings.clone(),
                None,
            )
        } else {
            let Some(account_id) = self.profile_id().map(str::to_owned) else {
                return;
            };
            let settings = self.settings();
            let explicit_settings =
                self.model_settings
                    .get(&self.model_key())
                    .cloned()
                    .or_else(|| {
                        (self.chat.is_none()
                            && (settings.model.is_some() || settings.effort.is_some()))
                        .then(|| settings.clone())
                    });
            (
                self.chat.clone(),
                account_id,
                self.project.clone(),
                settings,
                explicit_settings,
            )
        };
        let state = self.state.clone();
        let submitted = self
            .draft()
            .map(|draft| draft.text.clone())
            .unwrap_or_default();
        let title = match &operation {
            Operation::Send { message, .. } => message.text.trim().to_owned(),
            Operation::Command { .. } => "Code review".to_owned(),
        };
        let client_id = uuid::Uuid::new_v4().to_string();
        self.pending.insert(key.clone());
        if let Some(message_id) = queued_now
            && let Some(thread) = self.threads.get_mut(&key)
        {
            thread.sending_follow_up = Some(message_id);
            thread.error = None;
        }
        cx.emit(ConversationEvent::ActivityChanged);
        cx.notify();
        cx.spawn(async move |entity, cx| {
            let created = existing.is_none();
            let id = match existing {
                Some(id) => id,
                None => match codex_action(
                    &state,
                    Action::StartChat {
                        account_id,
                        project_id,
                        text: title,
                        model: settings.model.clone(),
                    },
                )
                .await
                {
                    Ok(value) => match value["id"].as_str() {
                        Some(id) => id.to_owned(),
                        None => {
                            let _ = entity.update(cx, |this, cx| {
                                this.operation_failed(
                                    &key,
                                    "Codex did not return a chat.".into(),
                                    cx,
                                )
                            });
                            return;
                        }
                    },
                    Err(error) => {
                        let _ =
                            entity.update(cx, |this, cx| this.operation_failed(&key, error, cx));
                        return;
                    }
                },
            };
            let mut starting_item = None;
            let mut steer = false;
            let mut message = None;
            let action = match operation {
                Operation::Send {
                    message: sent,
                    target,
                } => {
                    let attachments = sent.attachments.clone();
                    let images = cx
                        .background_executor()
                        .spawn(async move {
                            attachments
                                .iter()
                                .map(|attachment| (attachment.name.clone(), attachment.data_url()))
                                .collect::<Vec<_>>()
                        })
                        .await;
                    let text = sent.text.trim().to_owned();
                    let skills = sent.skills.clone();
                    let plan = sent.plan;
                    message = Some(sent);
                    match target {
                        SendTarget::Steer(turn_id) | SendTarget::QueuedNow(Some(turn_id)) => {
                            steer = true;
                            Action::Steer {
                                chat_id: id.clone(),
                                turn_id,
                                text,
                                skills,
                                images: images.into_iter().map(|(_, url)| url).collect(),
                                client_id: client_id.clone(),
                            }
                        }
                        SendTarget::Start | SendTarget::FollowUp | SendTarget::QueuedNow(None) => {
                            let mut parts = Vec::new();
                            if !text.is_empty() {
                                parts.push(json!({"type": "text", "text": text}));
                            }
                            parts.extend(images.iter().map(
                                |(name, url)| json!({"type": "image", "name": name, "url": url}),
                            ));
                            starting_item = Some(json!({
                                "id": client_id, "clientId": client_id,
                                "type": "userMessage", "content": parts,
                            }));
                            Action::Send {
                                chat_id: id.clone(),
                                text,
                                skills,
                                images: images.into_iter().map(|(_, url)| url).collect(),
                                client_id: client_id.clone(),
                                settings: explicit_settings,
                                collaboration_mode: plan.map(|plan| {
                                    if plan {
                                        CollaborationMode::Plan
                                    } else {
                                        CollaborationMode::Default
                                    }
                                }),
                            }
                        }
                    }
                }
                Operation::Command { command, argument } => Action::ThreadCommand {
                    chat_id: id.clone(),
                    command,
                    argument,
                    settings,
                },
            };
            if entity
                .update(cx, |this, cx| {
                    let thread = this.threads.entry(id.clone()).or_default();
                    if created {
                        thread.loaded = true;
                    }
                    if let Some(item) = starting_item {
                        thread.error = None;
                        thread.queued = Some(item);
                    }
                    if created {
                        let draft = this.drafts.remove(&key).unwrap_or_default();
                        this.drafts.insert(id.clone(), draft);
                        this.pending.insert(id.clone());
                        this.refresh(cx);
                        cx.emit(ConversationEvent::WorkspaceChanged);
                        if this.key() == key {
                            cx.emit(ConversationEvent::ChatSelected(id.clone()));
                        }
                    }
                    if let Some(message) = &message
                        && !follow_up
                        && queued_now.is_none()
                    {
                        this.clear_submitted_draft(&id, message, cx);
                    }
                    if this.follow {
                        this.timeline.scroll_to_bottom();
                    }
                    cx.notify();
                })
                .is_err()
            {
                return;
            }
            let result = codex_action(&state, action).await;
            let _ = entity.update(cx, |this, cx| {
                this.pending.remove(&key);
                this.pending.remove(&id);
                let thread = this.threads.entry(id.clone()).or_default();
                if queued_now.is_some() {
                    thread.sending_follow_up = None;
                }
                match result {
                    Ok(value) => {
                        if let Some(message_id) = queued_now {
                            thread.remove_follow_up(message_id);
                        }
                        if !value["turn"].is_null()
                            && (thread.queued.is_some() || message.is_none())
                        {
                            thread.start(&value["turn"]);
                        }
                        if !follow_up && !steer {
                            let draft = this.drafts.entry(id.clone()).or_default();
                            if message.is_none() && draft.text == submitted {
                                draft.text.clear();
                            }
                            let remaining_mentions = mentioned_skills(&draft.text);
                            draft
                                .skill_paths
                                .retain(|skill, _| remaining_mentions.contains(skill));
                            if this.chat.as_ref() == Some(&id) {
                                this.sync_input(cx);
                            }
                            this.model_settings.remove(&id);
                            this.refresh(cx);
                            if !value["chat"].is_null() {
                                cx.emit(ConversationEvent::WorkspaceChanged);
                                if let Some(fork) =
                                    value["chat"]["id"].as_str().filter(|fork| *fork != id)
                                    && this.chat.as_ref() == Some(&id)
                                {
                                    cx.emit(ConversationEvent::ChatSelected(fork.to_owned()));
                                }
                            }
                        }
                        if this.threads[&id].stop == StopState::WhenStarted {
                            this.stop_chat(&id, cx);
                        }
                    }
                    Err(error) => {
                        if thread
                            .queued
                            .as_ref()
                            .is_some_and(|item| item["id"] == client_id.as_str())
                        {
                            thread.queued = None;
                        }
                        if thread.stop == StopState::WhenStarted {
                            thread.stop = StopState::Idle;
                        }
                        thread.error = Some(error);
                        if queued_now.is_some() {
                            thread.queue_paused = true;
                        } else if let Some(message) = message {
                            if follow_up {
                                thread.follow_ups.push_front(message);
                                thread.queue_paused = true;
                            } else {
                                let draft = this.drafts.entry(id.clone()).or_default();
                                if draft.text.is_empty() && draft.attachments.is_empty() {
                                    draft.text = message.text;
                                    draft.attachments = message.attachments;
                                    draft.skill_paths.extend(
                                        message.skills.into_iter().filter_map(|skill| {
                                            skill.path.map(|path| (skill.name, path))
                                        }),
                                    );
                                    if this.chat.as_ref() == Some(&id) {
                                        this.sync_input(cx);
                                    }
                                } else {
                                    thread.follow_ups.push_front(message);
                                    thread.queue_paused = true;
                                }
                            }
                        }
                    }
                }
                this.dispatch_follow_up(&id, cx);
                if this.follow {
                    this.timeline.scroll_to_bottom();
                }
                cx.emit(ConversationEvent::ActivityChanged);
                cx.notify();
            });
        })
        .detach();
    }

    fn operation_failed(&mut self, key: &str, error: String, cx: &mut Context<Self>) {
        self.pending.remove(key);
        if self.key() == key {
            self.report(error, cx);
        }
        cx.emit(ConversationEvent::ActivityChanged);
    }

    fn dismiss_or_stop(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() || self.preview.take().is_some() || self.suggestions.is_open()
        {
            self.suggestions.dismiss();
        } else if let Some(id) = self.chat.clone() {
            self.stop_chat(&id, cx);
        }
        cx.notify();
    }

    fn stop_chat(&mut self, chat_id: &str, cx: &mut Context<Self>) {
        let Some(thread) = self.threads.get_mut(chat_id) else {
            return;
        };
        if matches!(thread.stop, StopState::Requested(_)) {
            return;
        }
        let Some(turn_id) = thread.active.clone() else {
            if thread.queued.is_some() {
                thread.stop = StopState::WhenStarted;
                cx.notify();
            }
            return;
        };
        thread.stop = StopState::Requested(turn_id.clone());
        let chat_id = chat_id.to_owned();
        let state = self.state.clone();
        cx.notify();
        cx.spawn(async move |entity, cx| {
            let result = codex_action(
                &state,
                Action::Interrupt {
                    chat_id: chat_id.clone(),
                    turn_id: turn_id.clone(),
                },
            )
            .await;
            if let Err(error) = result {
                let _ = entity.update(cx, |this, cx| {
                    let Some(thread) = this.threads.get_mut(&chat_id) else {
                        return;
                    };
                    if thread.stop == StopState::Requested(turn_id) {
                        thread.stop = StopState::Idle;
                        thread.error = Some(error);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn permission(&mut self, mode: PermissionMode, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if self.data.permission_mode == mode || self.busy() {
            return;
        }
        let state = self.state.clone();
        let prompt = (mode == PermissionMode::Full).then(|| window.prompt(
            PromptLevel::Warning,
            "Enable full access?",
            Some("Full access lets Codex run commands and modify files outside the project without asking. Enable it for all chats?"),
            &["Enable Full Access", "Cancel"],
            cx,
        ));
        cx.spawn(async move |entity, cx| {
            if let Some(prompt) = prompt
                && prompt.await != Ok(0)
            {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move { kraiven_core::set_permission_mode(&state, mode) })
                .await;
            let _ = entity.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.refresh(cx);
                    cx.emit(ConversationEvent::WorkspaceChanged);
                }
                Err(error) => this.report(error, cx),
            });
        })
        .detach();
        cx.notify();
    }
}

#[derive(Clone)]
struct Message {
    id: uuid::Uuid,
    text: String,
    attachments: Vec<Attachment>,
    skills: Vec<SkillMention>,
    plan: Option<bool>,
}

enum SendTarget {
    Start,
    FollowUp,
    Steer(String),
    QueuedNow(Option<String>),
}

enum Operation {
    Send {
        message: Message,
        target: SendTarget,
    },
    Command {
        command: ThreadCommand,
        argument: String,
    },
}

impl Render for Conversation {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window_active = window.is_window_active();
        if self.window_active != window_active {
            self.window_active = window_active;
            if window_active {
                self.mark_read(cx);
            }
        }
        let timeline = self.render_timeline(window, cx);
        let composer = self.render_composer(window, cx);
        let preview = self.render_preview(cx);
        div()
            .id("conversation")
            .relative()
            .track_focus(&self.focus)
            .key_context("KraivenChat")
            .on_action(cx.listener(|this, _: &input::Dismiss, window, cx| {
                let composing_prompt = this.input.focus_handle(cx).is_focused(window)
                    && this.input.read(cx).is_composing();
                let composing_queue_edit = this.thread()
                    .and_then(|thread| thread.queue_edit.as_ref())
                    .is_some_and(|edit| edit.is_composing(window, cx));
                if !composing_prompt && !composing_queue_edit {
                    this.dismiss_or_stop(cx);
                }
            }))
            .role(gpui::accesskit::Role::Region)
            .aria_label("Codex chat")
            .flex()
            .flex_col()
            .items_center()
            .size_full()
            .min_h_0()
            .min_w_0()
            .bg(rgb(CANVAS))
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .line_height(px(20.))
            .child(timeline)
            .children(composer)
            .children(preview)
    }
}
