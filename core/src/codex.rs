use crate::{
    chat_images, desktop, files, rewind,
    store::{message, Account, Chat, ModelSettings, PermissionMode, Result, Store},
    AppState,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{self as events, UnboundedReceiver, UnboundedSender};
use url::Url;

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Action {
    AddProfile {
        label: String,
    },
    Login {
        account_id: String,
    },
    CancelLogin {
        account_id: String,
    },
    Logout {
        account_id: String,
    },
    RemoveProfile {
        account_id: String,
    },
    Account {
        account_id: String,
    },
    Quota {
        account_id: String,
    },
    Models {
        account_id: String,
    },
    Skills {
        account_id: String,
        project_id: Option<String>,
    },
    ThreadCommand {
        chat_id: String,
        command: ThreadCommand,
        argument: String,
        settings: ModelSettings,
    },
    StartChat {
        account_id: String,
        project_id: Option<String>,
        text: String,
        model: Option<String>,
    },
    ReadChat {
        chat_id: String,
    },
    Send {
        chat_id: String,
        text: String,
        #[serde(default)]
        images: Vec<String>,
        #[serde(default)]
        skills: Vec<SkillMention>,
        client_id: String,
        settings: Option<ModelSettings>,
        collaboration_mode: Option<CollaborationMode>,
    },
    Steer {
        chat_id: String,
        turn_id: String,
        text: String,
        images: Vec<String>,
        skills: Vec<SkillMention>,
        client_id: String,
    },
    Rewind {
        chat_id: String,
        turn_id: String,
    },
    Interrupt {
        chat_id: String,
        turn_id: String,
    },
    Approve {
        account_id: String,
        request_id: Value,
        accepted: bool,
        answers: Option<Value>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThreadCommand {
    Compact,
    Review,
    Fork,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CollaborationMode {
    Default,
    Plan,
}

#[derive(Clone, Deserialize)]
pub struct SkillMention {
    pub name: String,
    pub path: Option<String>,
}

impl PermissionMode {
    fn approval_policy(self) -> &'static str {
        if self == Self::Full {
            "never"
        } else {
            "on-request"
        }
    }

    fn reviewer(self) -> &'static str {
        if self == Self::Auto {
            "auto_review"
        } else {
            "user"
        }
    }

    fn sandbox(self) -> &'static str {
        if self == Self::Full {
            "danger-full-access"
        } else {
            "workspace-write"
        }
    }

    fn turn_sandbox(self, cwd: &Path) -> Value {
        if self == Self::Full {
            json!({ "type": "dangerFullAccess" })
        } else {
            json!({
                "type": "workspaceWrite", "writableRoots": [cwd], "networkAccess": false,
                "excludeTmpdirEnvVar": false, "excludeSlashTmp": false,
            })
        }
    }
}

#[derive(Default)]
pub struct Codex {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    workspace_mutation: Mutex<()>,
    checkpoints: Arc<Mutex<Checkpoints>>,
    login: Arc<Mutex<Login>>,
    closing: AtomicBool,
}

type Checkpoints = HashMap<(String, String), RunningCheckpoint>;
type Login = Option<(String, String)>;

#[derive(Default)]
pub(crate) struct Events(Mutex<Vec<UnboundedSender<Value>>>);

impl Events {
    pub(crate) fn subscribe(&self) -> UnboundedReceiver<Value> {
        let (sender, receiver) = events::unbounded_channel();
        let mut subscribers = self.0.lock().unwrap();
        subscribers.retain(|subscriber| !subscriber.is_closed());
        subscribers.push(sender);
        receiver
    }

    fn emit(&self, profile: &str, method: &str, params: &Value, id: &Value) {
        let event = json!({
            "accountId": profile, "method": method, "params": params, "requestId": id
        });
        self.0
            .lock()
            .unwrap()
            .retain(|sender| sender.send(event.clone()).is_ok());
    }
}

struct SessionContext {
    store: Arc<Store>,
    events: Arc<Events>,
    checkpoints: Arc<Mutex<Checkpoints>>,
    login: Arc<Mutex<Login>>,
}

struct RunningCheckpoint {
    root: PathBuf,
    turn: Option<String>,
    capture: Option<rewind::Capture>,
}

struct Session {
    child: Mutex<Child>,
    wire: Arc<Wire>,
    loaded: Mutex<HashSet<String>>,
    turn_start: Mutex<()>,
}

struct Wire {
    input: Mutex<ChildStdin>,
    pending: Mutex<HashMap<u64, mpsc::Sender<Result<Value>>>>,
    approvals: Mutex<HashMap<String, (String, Value)>>,
    active: Mutex<HashMap<String, String>>,
    counter: AtomicU64,
    alive: AtomicBool,
}

impl Wire {
    fn write(&self, value: &Value) -> Result<()> {
        let mut input = self.input.lock().unwrap();
        serde_json::to_writer(&mut *input, value).map_err(message)?;
        input.write_all(b"\n").map_err(message)?;
        input.flush().map_err(message)
    }

    fn request(&self, method: &str, params: Value) -> Result<Value> {
        if !self.alive.load(Ordering::Acquire) {
            return Err("The Codex session is closed.".into());
        }
        let id = self.counter.fetch_add(1, Ordering::Relaxed);
        let (send, receive) = mpsc::channel();
        self.pending.lock().unwrap().insert(id, send);
        let result = self
            .write(&json!({ "id": id, "method": method, "params": params }))
            .and_then(|_| {
                receive
                    .recv_timeout(Duration::from_secs(60))
                    .map_err(|_| format!("Codex did not respond to {method}."))?
            });
        self.pending.lock().unwrap().remove(&id);
        result
    }

    fn skills(&self, cwd: &Path) -> Result<Vec<Value>> {
        let response =
            self.request("skills/list", json!({ "cwds": [cwd], "forceReload": true }))?;
        let data = response["data"]
            .as_array()
            .ok_or("Codex returned an invalid skills list.")?;
        Ok(data
            .iter()
            .filter_map(|entry| entry["skills"].as_array())
            .flatten()
            .filter(|skill| skill["enabled"] == true)
            .cloned()
            .collect())
    }

    fn skill_inputs(&self, cwd: &Path, mentions: Vec<SkillMention>) -> Result<Vec<Value>> {
        if mentions.is_empty() {
            return Ok(Vec::new());
        }
        let catalog = self.skills(cwd)?;
        let mut input = Vec::new();
        for mention in mentions {
            let mut matching = catalog.iter().filter(|skill| {
                skill["name"] == mention.name
                    && mention
                        .path
                        .as_ref()
                        .is_none_or(|path| skill["path"] == *path)
            });
            let Some(skill) = matching.next() else {
                if mention.path.is_some() {
                    return Err(format!(
                        "${} is no longer available. Choose it again from the skills list.",
                        mention.name
                    ));
                }
                continue;
            };
            if matching.any(|other| other["path"] != skill["path"]) {
                return Err(format!(
                    "Several skills are named ${}. Choose one from the skills list.",
                    mention.name
                ));
            }
            input.push(json!({ "type": "skill", "name": skill["name"], "path": skill["path"] }));
        }
        Ok(input)
    }

    fn history_pages(&self, method: &str, mut params: Value) -> Result<Vec<Value>> {
        let mut rows = Vec::new();
        let mut cursors = HashSet::new();
        loop {
            let mut response = self.request(method, params.clone())?;
            let data = response["data"]
                .as_array_mut()
                .ok_or("Codex returned an invalid history page.")?;
            rows.append(data);
            let Some(cursor) = response["nextCursor"].as_str() else {
                return Ok(rows);
            };
            if !cursors.insert(cursor.to_owned()) {
                return Err("Codex repeated a history cursor.".into());
            }
            params["cursor"] = json!(cursor);
        }
    }

    fn read_chat(&self, id: &str) -> Result<Value> {
        let metadata = self.request("thread/read", json!({ "threadId": id }))?;
        let mut response = if metadata["thread"]["historyMode"] == "paginated" {
            metadata
        } else {
            self.request(
                "thread/read",
                json!({ "threadId": id, "includeTurns": true }),
            )?
        };
        let thread = &mut response["thread"];
        if thread["historyMode"] == "paginated" {
            let mut turns = self.history_pages(
                "thread/turns/list",
                json!({
                    "threadId": id, "sortDirection": "asc", "limit": 100, "itemsView": "notLoaded"
                }),
            )?;
            if !turns.is_empty() {
                let entries = self.history_pages(
                    "thread/items/list",
                    json!({
                        "threadId": id, "sortDirection": "asc", "limit": 100
                    }),
                )?;
                let mut items_by_turn: HashMap<String, Vec<Value>> = HashMap::new();
                for mut entry in entries {
                    let turn_id = entry["turnId"].as_str().map(str::to_owned);
                    if let (Some(id), Some(item)) = (turn_id, display_item(entry["item"].take())) {
                        items_by_turn.entry(id).or_default().push(item);
                    }
                }
                for turn in &mut turns {
                    let items = turn["id"]
                        .as_str()
                        .and_then(|id| items_by_turn.remove(id))
                        .unwrap_or_default();
                    turn["items"] = Value::Array(items);
                }
            }
            thread["turns"] = Value::Array(turns);
        } else if let Some(turns) = thread["turns"].as_array_mut() {
            for turn in turns {
                keep_display_items(turn);
            }
        }
        Ok(thread.take())
    }

    fn receive(&self, context: &SessionContext, profile: &str, packet: Value) {
        let id = &packet["id"];
        let Some(method) = packet["method"].as_str() else {
            if let Some(sender) = id
                .as_u64()
                .and_then(|id| self.pending.lock().unwrap().remove(&id))
            {
                let result = if let Some(error) = packet["error"]["message"].as_str() {
                    Err(error.to_owned())
                } else {
                    Ok(packet["result"].clone())
                };
                let _ = sender.send(result);
            }
            return;
        };

        let params = &packet["params"];
        if !id.is_null() {
            if matches!(
                method,
                "item/commandExecution/requestApproval"
                    | "item/fileChange/requestApproval"
                    | "item/permissions/requestApproval"
                    | "item/tool/requestUserInput"
            ) {
                let new_request = self
                    .approvals
                    .lock()
                    .unwrap()
                    .insert(id.to_string(), (method.into(), params.clone()))
                    .is_none();
                context.events.emit(profile, method, params, id);
                if new_request {
                    let title = if method == "item/tool/requestUserInput" {
                        "Codex needs an answer"
                    } else {
                        "Codex needs your approval"
                    };
                    notify_chat(&context.store, params, title);
                }
            } else {
                let _ = self.write(&json!({"id": id, "error": {"code": -32601, "message": "This request is not supported in Kraiven"}}));
            }
            return;
        }

        let mut checkpoint_saved = false;
        match method {
            "turn/started" => {
                if let (Some(thread), Some(turn)) =
                    (params["threadId"].as_str(), params["turn"]["id"].as_str())
                {
                    if let Some(checkpoint) = context
                        .checkpoints
                        .lock()
                        .unwrap()
                        .get_mut(&(profile.into(), thread.into()))
                    {
                        checkpoint.turn = Some(turn.into());
                    }
                    if let Err(error) = context
                        .store
                        .profile_path(profile)
                        .and_then(|home| crate::history::record_turn(&home, turn))
                    {
                        eprintln!("Could not record Kraiven turn for usage: {error}");
                    }
                    self.active
                        .lock()
                        .unwrap()
                        .insert(thread.into(), turn.into());
                }
            }
            "turn/completed" => {
                if let (Some(thread), Some(turn)) =
                    (params["threadId"].as_str(), params["turn"]["id"].as_str())
                {
                    let key = (profile.into(), thread.into());
                    {
                        let mut checkpoints = context.checkpoints.lock().unwrap();
                        if checkpoints
                            .get(&key)
                            .is_some_and(|entry| entry.turn.as_deref() == Some(turn))
                        {
                            let entry = checkpoints.remove(&key).unwrap();
                            if let Some(capture) = entry.capture {
                                match capture.finish(thread, turn) {
                                    Ok(()) => checkpoint_saved = true,
                                    Err(error) => {
                                        eprintln!("Could not finish file checkpoint: {error}")
                                    }
                                }
                            }
                        }
                    }
                    let finished = {
                        let mut active = self.active.lock().unwrap();
                        active.get(thread).is_some_and(|id| id == turn)
                            && active.remove(thread).is_some()
                    };
                    if finished {
                        match params["turn"]["status"].as_str() {
                            Some("completed") => {
                                notify_chat(&context.store, params, "Codex finished")
                            }
                            Some("failed") => {
                                notify_chat(&context.store, params, "Codex turn failed")
                            }
                            _ => {}
                        }
                    }
                }
            }
            "serverRequest/resolved" => {
                self.approvals
                    .lock()
                    .unwrap()
                    .remove(&params["requestId"].to_string());
            }
            "account/login/completed" => {
                let mut pending = context.login.lock().unwrap();
                if let Some((id, login_id)) = pending.as_ref() {
                    if id == profile && params["loginId"].as_str() == Some(login_id) {
                        pending.take();
                    }
                }
            }
            _ => {}
        }

        if matches!(
            method,
            "turn/started"
                | "turn/completed"
                | "turn/diff/updated"
                | "turn/plan/updated"
                | "thread/tokenUsage/updated"
                | "item/started"
                | "item/completed"
                | "item/agentMessage/delta"
                | "item/plan/delta"
                | "item/commandExecution/outputDelta"
                | "item/fileChange/patchUpdated"
                | "serverRequest/resolved"
                | "account/login/completed"
                | "account/updated"
                | "account/rateLimits/updated"
                | "error"
        ) {
            match method {
                "item/started" | "item/completed" => {
                    if let Some(item) = display_item(params["item"].clone()) {
                        let visible = json!({ "threadId": params["threadId"], "turnId": params["turnId"], "item": item });
                        context.events.emit(profile, method, &visible, &Value::Null);
                    }
                }
                "turn/started" | "turn/completed" => {
                    let mut visible = params.clone();
                    keep_display_items(&mut visible["turn"]);
                    if method == "turn/completed" {
                        visible["turn"]["fileCheckpoint"] = json!(checkpoint_saved);
                    }
                    context.events.emit(profile, method, &visible, &Value::Null);
                }
                _ => context.events.emit(profile, method, params, &Value::Null),
            }
        }
    }

    fn answer(&self, id: &Value, accepted: bool, answers: Option<Value>) -> Result<()> {
        let mut approvals = self.approvals.lock().unwrap();
        let key = id.to_string();
        let (method, params) = approvals
            .get(&key)
            .ok_or("This request has already been resolved.")?;
        let result = match method.as_str() {
            "item/permissions/requestApproval" => json!({
                "permissions": if accepted { params["permissions"].clone() } else { json!({}) },
                "scope": "turn"
            }),
            "item/tool/requestUserInput" => {
                json!({ "answers": answers.unwrap_or_else(|| json!({})) })
            }
            _ => json!({ "decision": if accepted { "accept" } else { "decline" } }),
        };
        self.write(&json!({ "id": id, "result": result }))?;
        approvals.remove(&key);
        Ok(())
    }
}

fn display_item(mut item: Value) -> Option<Value> {
    let kind = item.get("type")?.as_str()?;
    match kind {
        "userMessage"
        | "agentMessage"
        | "plan"
        | "commandExecution"
        | "fileChange"
        | "mcpToolCall"
        | "dynamicToolCall"
        | "collabAgentToolCall"
        | "webSearch"
        | "imageGeneration"
        | "imageView"
        | "contextCompaction" => {}
        _ => return None,
    }
    let generated = kind == "imageGeneration";
    let view_image = kind == "imageView";
    let object = item.as_object_mut()?;
    object.retain(|field, _| {
        (generated && matches!(field.as_str(), "result" | "savedPath" | "revisedPrompt"))
            || (view_image && field == "path")
            || matches!(
                field.as_str(),
                "id" | "type"
                    | "text"
                    | "phase"
                    | "clientId"
                    | "content"
                    | "command"
                    | "commandActions"
                    | "status"
                    | "exitCode"
                    | "aggregatedOutput"
                    | "changes"
                    | "server"
                    | "tool"
                    | "name"
                    | "query"
                    | "success"
                    | "error"
            )
    });
    if let Some(content) = object.get_mut("content").and_then(Value::as_array_mut) {
        content
            .retain(|part| matches!(part["type"].as_str(), Some("text" | "image" | "localImage")));
    }
    Some(item)
}

fn keep_display_items(turn: &mut Value) {
    if let Some(items) = turn.get_mut("items").and_then(Value::as_array_mut) {
        *items = std::mem::take(items)
            .into_iter()
            .filter_map(display_item)
            .collect();
    }
}

fn notify_chat(store: &Store, params: &Value, title: &str) {
    let Some(id) = params["threadId"].as_str() else {
        return;
    };
    let Ok(chat) = store.chat(id) else {
        return;
    };
    if !chat.archived {
        desktop::notify(title, &chat.title);
    }
}

fn executable_dirs() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<_> = std::env::split_paths(&path)
        .filter(|path| path.is_absolute())
        .collect();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        dirs.extend([home.join(".local/bin"), home.join(".cargo/bin")]);
    }
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
    dirs
}

fn executable(dirs: &[PathBuf]) -> Result<PathBuf> {
    dirs.iter()
        .map(|dir| dir.join("codex"))
        .find(|path| {
            let Ok(metadata) = path.metadata() else {
                return false;
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            metadata.is_file()
        })
        .ok_or_else(|| "Codex CLI is missing. Install it or add it to PATH.".into())
}

impl Session {
    fn open(context: SessionContext, profile: String, home: PathBuf) -> Result<Self> {
        let paths = executable_dirs();
        let mut command = Command::new(executable(&paths)?);
        if let Ok(path) = std::env::join_paths(paths) {
            command.env("PATH", path);
        }
        let sqlite_home = serde_json::to_string(&context.store.history_home).map_err(message)?;
        let mut child = command
            .arg("-c")
            .arg(format!("sqlite_home={sqlite_home}"))
            .args(["app-server", "--listen", "stdio://"])
            .current_dir(&home)
            .env("CODEX_HOME", &home)
            .env_remove("OPENAI_API_KEY")
            .env_remove("CODEX_API_KEY")
            .env_remove("CODEX_ACCESS_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(message)?;
        let stdout = child.stdout.take().unwrap();
        let wire = Arc::new(Wire {
            input: Mutex::new(child.stdin.take().unwrap()),
            pending: Mutex::default(),
            approvals: Mutex::default(),
            active: Mutex::default(),
            counter: AtomicU64::new(1),
            alive: AtomicBool::new(true),
        });
        let reader = wire.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout)
                .lines()
                .map_while(std::result::Result::ok)
            {
                if let Ok(packet) = serde_json::from_str(&line) {
                    reader.receive(&context, &profile, packet);
                }
            }
            context
                .checkpoints
                .lock()
                .unwrap()
                .retain(|(account, _), _| account != &profile);
            reader.alive.store(false, Ordering::Release);
            for (_, sender) in reader.pending.lock().unwrap().drain() {
                let _ = sender.send(Err("Codex closed the connection.".into()));
            }
            let mut pending = context.login.lock().unwrap();
            if pending.as_ref().is_some_and(|(id, _)| id == &profile) {
                pending.take();
            }
            drop(pending);
            context
                .events
                .emit(&profile, "connection/closed", &Value::Null, &Value::Null);
        });
        let session = Self {
            child: Mutex::new(child),
            wire,
            loaded: Mutex::default(),
            turn_start: Mutex::default(),
        };
        session.wire.request("initialize", json!({
            "clientInfo": {"name": "kraiven", "title": "Kraiven", "version": env!("CARGO_PKG_VERSION")},
            "capabilities": { "experimentalApi": true, "requestAttestation": false }
        }))?;
        session.wire.write(&json!({ "method": "initialized" }))?;
        let index = session.wire.clone();
        std::thread::spawn(move || {
            crate::history::index_pending(&home, |id| {
                index
                    .request("thread/read", json!({ "threadId": id }))
                    .is_ok_and(|response| response["thread"]["id"] == id)
            });
        });
        Ok(session)
    }

    fn resume(&self, id: &str, cwd: &Path, mode: PermissionMode) -> Result<()> {
        if !self.loaded.lock().unwrap().contains(id) {
            self.wire.request("thread/resume", json!({
                "threadId": id, "cwd": cwd, "excludeTurns": true,
                "approvalPolicy": mode.approval_policy(), "approvalsReviewer": mode.reviewer(), "sandbox": mode.sandbox()
            }))?;
            self.loaded.lock().unwrap().insert(id.into());
        }
        Ok(())
    }

    fn require_idle(&self, id: &str) -> Result<()> {
        if self.wire.active.lock().unwrap().contains_key(id) {
            return Err("A task is already running in this chat.".into());
        }
        Ok(())
    }

    fn stop(&self) {
        self.wire.alive.store(false, Ordering::Release);
        let mut child = self.child.lock().unwrap();
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Codex {
    fn start_checkpointed_turn(
        &self,
        store: &Store,
        chat: &Chat,
        cwd: &Path,
        send: impl FnOnce() -> Result<Value>,
    ) -> Result<Value> {
        let key = (chat.account_id.clone(), chat.id.clone());
        {
            let mut checkpoints = self.checkpoints.lock().unwrap();
            let mut overlapping = false;
            for entry in checkpoints.values_mut() {
                if cwd.starts_with(&entry.root) || entry.root.starts_with(cwd) {
                    overlapping = true;
                    entry.capture = None;
                }
            }
            let capture = if overlapping {
                None
            } else {
                match store
                    .rewind_dir()
                    .and_then(|storage| rewind::Capture::start(storage, cwd))
                {
                    Ok(capture) => Some(capture),
                    Err(error) => {
                        eprintln!("Could not start file checkpoint: {error}");
                        None
                    }
                }
            };
            checkpoints.insert(
                key.clone(),
                RunningCheckpoint {
                    root: cwd.into(),
                    turn: None,
                    capture,
                },
            );
        }
        let result = send();
        if result.is_err() {
            let mut checkpoints = self.checkpoints.lock().unwrap();
            if checkpoints
                .get(&key)
                .is_some_and(|entry| entry.turn.is_none())
            {
                checkpoints.remove(&key);
            }
        }
        result
    }

    pub fn shutdown(&self) {
        self.closing.store(true, Ordering::Release);
        let sessions = std::mem::take(&mut *self.sessions.lock().unwrap());
        for session in sessions.into_values() {
            session.stop();
        }
    }

    fn session(&self, app: &AppState, store: &Store, id: &str) -> Result<Arc<Session>> {
        store.account(id)?;
        let mut sessions = self.sessions.lock().unwrap();
        if self.closing.load(Ordering::Acquire) {
            return Err("Kraiven is closing.".into());
        }
        if let Some(session) = sessions
            .get(id)
            .filter(|s| s.wire.alive.load(Ordering::Acquire))
        {
            return Ok(session.clone());
        }
        let session = Arc::new(Session::open(
            SessionContext {
                store: app.store.clone(),
                events: app.codex_events.clone(),
                checkpoints: self.checkpoints.clone(),
                login: self.login.clone(),
            },
            id.into(),
            store.profile_dir(id)?,
        )?);
        sessions.insert(id.into(), session.clone());
        Ok(session)
    }

    fn account(&self, store: &Store, id: &str, session: &Session) -> Result<Value> {
        let read = session
            .wire
            .request("account/read", json!({ "refreshToken": false }))?;
        let signed_in = &read["account"];
        if signed_in["type"] != "chatgpt" {
            return Ok(Value::Null);
        }

        let email = signed_in["email"].as_str();
        let user_id = read["userId"].as_str();
        let workspace = signed_in["workspaceName"].as_str();
        let current = store.account(id)?;
        let mismatch = differs(current.email.as_deref(), email)
            || differs(current.user_id.as_deref(), user_id)
            || differs(current.workspace.as_deref(), workspace);
        if mismatch {
            return Err("This profile is linked to another ChatGPT account or workspace. Disconnect it and sign in with the original account.".into());
        }
        if current.email.as_deref() != email
            || current.user_id.as_deref() != user_id
            || current.workspace.as_deref() != workspace
        {
            store.update(|data| {
                let account = data
                    .accounts
                    .iter_mut()
                    .find(|a| a.id == id)
                    .ok_or("Profile not found.")?;
                if let Some(email) = email {
                    account.email = Some(email.into());
                }
                if let Some(user_id) = user_id {
                    account.user_id = Some(user_id.into());
                }
                if let Some(workspace) = workspace {
                    account.workspace = Some(workspace.into());
                }
                Ok(())
            })?;
        }
        Ok(signed_in.clone())
    }

    fn authenticated(&self, app: &AppState, store: &Store, id: &str) -> Result<Arc<Session>> {
        let session = self.session(app, store, id)?;
        if self.account(store, id, &session)?.is_null() {
            return Err("Connect a ChatGPT account to continue.".into());
        }
        Ok(session)
    }

    fn login(&self, app: &AppState, store: &Store, id: &str) -> Result<Value> {
        let session = self.session(app, store, id)?;
        let mut active = self.login.lock().unwrap();
        if active.is_some() {
            return Err("A sign-in is already in progress.".into());
        }
        // Reserve the browser callback while the server starts its login listener.
        *active = Some((id.into(), String::new()));
        drop(active);
        let result = session
            .wire
            .request("account/login/start", json!({ "type": "chatgpt" }))
            .and_then(|response| {
                let login_id = response["loginId"]
                    .as_str()
                    .ok_or("Codex did not return a sign-in ID.")?;
                if let Some(pending) = self.login.lock().unwrap().as_mut() {
                    pending.1 = login_id.into();
                }
                let open = || -> Result<()> {
                    let url = Url::parse(
                        response["authUrl"]
                            .as_str()
                            .ok_or("Codex did not return a sign-in URL.")?,
                    )
                    .map_err(message)?;
                    if url.scheme() != "https"
                        || !url.username().is_empty()
                        || url.password().is_some()
                        || !matches!(
                            url.host_str(),
                            Some("auth.openai.com" | "chatgpt.com" | "auth0.openai.com")
                        )
                    {
                        return Err("Unexpected ChatGPT sign-in URL.".into());
                    }
                    desktop::open(url.as_str())
                };
                if let Err(error) = open() {
                    let _ = session
                        .wire
                        .request("account/login/cancel", json!({ "loginId": login_id }));
                    return Err(error);
                }
                Ok(json!({ "loginId": login_id }))
            });
        if result.is_err() {
            self.login.lock().unwrap().take();
        }
        result
    }

    pub fn chat_is_running(&self, account_id: &str, chat_id: &str) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(account_id)
            .is_some_and(|session| session.wire.active.lock().unwrap().contains_key(chat_id))
    }

    pub fn run(&self, app: &AppState, store: &Store, action: Action) -> Result<Value> {
        match action {
            Action::AddProfile { label } => {
                let label = label.trim();
                if label.is_empty() || label.chars().count() > 60 {
                    return Err("Enter a profile name of up to 60 characters.".into());
                }
                store.update(|data| {
                    let account = Account {
                        id: uuid::Uuid::new_v4().to_string(),
                        label: label.into(),
                        email: None,
                        user_id: None,
                        workspace: None,
                    };
                    data.accounts.push(account.clone());
                    Ok(json!(account))
                })
            }
            Action::Login { account_id } => self.login(app, store, &account_id),
            Action::CancelLogin { account_id } => {
                let login_id = self
                    .login
                    .lock()
                    .unwrap()
                    .as_ref()
                    .filter(|(id, login)| id == &account_id && !login.is_empty())
                    .map(|(_, login)| login.clone());
                if let Some(login_id) = login_id {
                    let session = self.session(app, store, &account_id)?;
                    session
                        .wire
                        .request("account/login/cancel", json!({ "loginId": login_id }))?;
                    let mut pending = self.login.lock().unwrap();
                    if pending.as_ref().is_some_and(|(_, id)| id == &login_id) {
                        pending.take();
                    }
                }
                Ok(Value::Null)
            }
            Action::Logout { account_id } => {
                let session = self.session(app, store, &account_id)?;
                let _gate = session.turn_start.lock().unwrap();
                if !session.wire.active.lock().unwrap().is_empty() {
                    return Err("Stop active chats before disconnecting this account.".into());
                }
                session.wire.request("account/logout", Value::Null)?;
                Ok(Value::Null)
            }
            Action::RemoveProfile { account_id } => {
                store.account(&account_id)?;
                if store
                    .snapshot()
                    .chats
                    .iter()
                    .any(|c| c.account_id == account_id)
                {
                    return Err(
                        "This profile has saved chats. You can disconnect its account.".into(),
                    );
                }
                if self
                    .login
                    .lock()
                    .unwrap()
                    .as_ref()
                    .is_some_and(|(id, _)| id == &account_id)
                {
                    return Err("Cancel sign-in before removing this profile.".into());
                }
                let session = self.session(app, store, &account_id)?;
                if session.wire.request("account/read", json!({}))?["account"].is_object() {
                    return Err("Disconnect this profile first.".into());
                }
                self.sessions.lock().unwrap().remove(&account_id);
                session.stop();
                store.update(|data| {
                    data.accounts.retain(|a| a.id != account_id);
                    for project in &mut data.projects {
                        if project.default_account.as_deref() == Some(&account_id) {
                            project.default_account = None;
                        }
                    }
                    for group in &mut data.project_groups {
                        if group.default_account.as_deref() == Some(&account_id) {
                            group.default_account = None;
                        }
                    }
                    Ok(Value::Null)
                })
            }
            Action::Account { account_id } => {
                let session = self.session(app, store, &account_id)?;
                self.account(store, &account_id, &session)
            }
            Action::Quota { account_id } => {
                let session = self.authenticated(app, store, &account_id)?;
                session.wire.request("account/rateLimits/read", Value::Null)
            }
            Action::Models { account_id } => {
                let session = self.authenticated(app, store, &account_id)?;
                session.wire.request("model/list", json!({ "limit": 100 }))
            }
            Action::Skills {
                account_id,
                project_id,
            } => {
                let cwd = files::root(&store.workspace_dir(project_id.as_deref())?)?;
                let session = self.authenticated(app, store, &account_id)?;
                Ok(json!(session.wire.skills(&cwd)?))
            }
            Action::ThreadCommand {
                chat_id,
                command,
                argument,
                settings,
            } => {
                let chat = store.chat(&chat_id)?;
                if chat.archived {
                    return Err("Restore this chat before running commands.".into());
                }
                let cwd = files::root(&store.workspace_dir(chat.project_id.as_deref())?)?;
                let session = self.authenticated(app, store, &chat.account_id)?;
                let _gate = session.turn_start.lock().unwrap();
                session.require_idle(&chat_id)?;
                let mode = store.permission_mode();
                let _workspace = self.workspace_mutation.lock().unwrap();
                match command {
                    ThreadCommand::Compact => {
                        session.resume(&chat_id, &cwd, mode)?;
                        self.start_checkpointed_turn(store, &chat, &cwd, || {
                            session
                                .wire
                                .request("thread/compact/start", json!({ "threadId": chat_id }))
                        })
                    }
                    ThreadCommand::Review => {
                        session.resume(&chat_id, &cwd, mode)?;
                        session.wire.request("thread/settings/update", json!({
                            "threadId": chat_id, "model": settings.model, "effort": settings.effort,
                            "approvalPolicy": mode.approval_policy(), "approvalsReviewer": mode.reviewer(),
                            "sandboxPolicy": mode.turn_sandbox(&cwd)
                        }))?;
                        let target = if argument.trim().is_empty() {
                            json!({ "type": "uncommittedChanges" })
                        } else {
                            json!({ "type": "custom", "instructions": argument })
                        };
                        let mut response =
                            self.start_checkpointed_turn(store, &chat, &cwd, || {
                                session.wire.request(
                                    "review/start",
                                    json!({
                                        "threadId": chat_id, "target": target, "delivery": "inline"
                                    }),
                                )
                            })?;
                        keep_display_items(&mut response["turn"]);
                        Ok(response)
                    }
                    ThreadCommand::Fork => {
                        let response = session.wire.request("thread/fork", json!({
                            "threadId": chat_id, "cwd": cwd, "excludeTurns": true,
                            "approvalPolicy": mode.approval_policy(), "approvalsReviewer": mode.reviewer(),
                            "sandbox": mode.sandbox()
                        }))?;
                        let id = response["thread"]["id"]
                            .as_str()
                            .ok_or("Codex did not return a forked chat.")?
                            .to_owned();
                        let fork = Chat {
                            id,
                            title: format!("Fork of {}", chat.title)
                                .chars()
                                .take(100)
                                .collect(),
                            ..chat
                        };
                        session.loaded.lock().unwrap().insert(fork.id.clone());
                        store.update(|data| {
                            data.chats.push(fork.clone());
                            Ok(json!({ "chat": fork }))
                        })
                    }
                }
            }
            Action::StartChat {
                account_id,
                project_id,
                text,
                model,
            } => {
                let cwd = files::root(&store.workspace_dir(project_id.as_deref())?)?;
                let session = self.authenticated(app, store, &account_id)?;
                let mode = store.permission_mode();
                let response = session.wire.request(
                    "thread/start",
                    json!({
                        "cwd": cwd, "model": model, "approvalPolicy": mode.approval_policy(),
                        "approvalsReviewer": mode.reviewer(), "sandbox": mode.sandbox()
                    }),
                )?;
                let id = response["thread"]["id"]
                    .as_str()
                    .ok_or("Codex did not return a chat.")?
                    .to_owned();
                let title: String = text
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(72)
                    .collect();
                let title = if title.is_empty() {
                    "Image attachment".into()
                } else {
                    title
                };
                let model = response["model"].as_str().map(str::to_owned).or(model);
                let chat = Chat {
                    id,
                    project_id,
                    account_id,
                    title,
                    archived: false,
                    settings: ModelSettings {
                        model,
                        ..ModelSettings::default()
                    },
                };
                session.loaded.lock().unwrap().insert(chat.id.clone());
                store.update(|data| {
                    data.chats.push(chat.clone());
                    Ok(json!(chat))
                })
            }
            Action::ReadChat { chat_id } => {
                let chat = store.chat(&chat_id)?;
                let session = self.session(app, store, &chat.account_id)?;
                let mut thread = session.wire.read_chat(&chat_id)?;
                if thread["historyMode"] == "paginated" {
                    if let (Ok(storage), Some(turns)) =
                        (store.rewind_dir(), thread["turns"].as_array_mut())
                    {
                        for turn in turns {
                            turn["fileCheckpoint"] = json!(turn["id"]
                                .as_str()
                                .is_some_and(|id| rewind::available(&storage, &chat_id, id)));
                        }
                    }
                }
                Ok(json!({
                    "thread": thread,
                    "approvals": session.wire.approvals.lock().unwrap().iter()
                        .filter(|(_, (_, params))| params["threadId"] == chat_id)
                        .map(|(id, (method, params))| json!({
                            "accountId": chat.account_id, "requestId": serde_json::from_str::<Value>(id).unwrap_or_default(),
                            "method": method, "params": params
                        })).collect::<Vec<_>>()
                }))
            }
            Action::Send {
                chat_id,
                text,
                images,
                skills,
                client_id,
                settings,
                collaboration_mode,
            } => {
                let mut input = chat_images::turn_input(text, images)?;
                let mut chat = store.chat(&chat_id)?;
                if chat.archived {
                    return Err("Restore this chat before sending a message.".into());
                }
                let cwd = files::root(&store.workspace_dir(chat.project_id.as_deref())?)?;
                let session = self.session(app, store, &chat.account_id)?;
                let _gate = session.turn_start.lock().unwrap();
                if self.account(store, &chat.account_id, &session)?.is_null() {
                    return Err("Connect the account for this chat to continue.".into());
                }
                session.require_idle(&chat_id)?;
                let mode = store.permission_mode();
                input.extend(session.wire.skill_inputs(&cwd, skills)?);
                session.resume(&chat_id, &cwd, mode)?;
                let selected = settings.is_some();
                let mut next = settings.unwrap_or_else(|| chat.settings.clone());
                if next.model.is_none() {
                    next.model = chat.settings.model.clone();
                }
                if next != chat.settings {
                    store.update(|data| {
                        let saved = data
                            .chats
                            .iter_mut()
                            .find(|saved| saved.id == chat_id)
                            .ok_or("Chat not found.")?;
                        saved.settings = next.clone();
                        Ok(())
                    })?;
                    chat.settings = next;
                }
                let model = if selected
                    || chat.settings.effort.is_some()
                    || chat.settings.service_tier.is_some()
                {
                    chat.settings.model.as_deref()
                } else {
                    None
                };
                let mut params = json!({
                    "threadId": chat_id, "clientUserMessageId": client_id,
                    "input": input,
                    "model": model, "effort": chat.settings.effort,
                    "serviceTierForTurn": chat.settings.service_tier,
                    "approvalPolicy": mode.approval_policy(), "approvalsReviewer": mode.reviewer(),
                    "sandboxPolicy": mode.turn_sandbox(&cwd),
                });
                if let Some(collaboration_mode) = collaboration_mode {
                    let model = chat
                        .settings
                        .model
                        .as_deref()
                        .ok_or("Select a model to use Plan mode.")?;
                    params["collaborationMode"] = json!({
                        "mode": match collaboration_mode {
                            CollaborationMode::Default => "default",
                            CollaborationMode::Plan => "plan",
                        },
                        "settings": { "model": model, "reasoning_effort": chat.settings.effort, "developer_instructions": null }
                    });
                }
                let _workspace = self.workspace_mutation.lock().unwrap();
                let mut response = self.start_checkpointed_turn(store, &chat, &cwd, || {
                    session.wire.request("turn/start", params)
                })?;
                keep_display_items(&mut response["turn"]);
                Ok(json!({ "turn": response["turn"], "chat": store.chat(&chat_id)? }))
            }
            Action::Rewind { chat_id, turn_id } => {
                let chat = store.chat(&chat_id)?;
                if chat.archived {
                    return Err("Restore this chat before rewinding.".into());
                }
                let cwd = files::root(&store.workspace_dir(chat.project_id.as_deref())?)?;
                let session = self.authenticated(app, store, &chat.account_id)?;
                let _gate = session.turn_start.lock().unwrap();
                let _workspace = self.workspace_mutation.lock().unwrap();
                session.require_idle(&chat_id)?;
                if self
                    .checkpoints
                    .lock()
                    .unwrap()
                    .values()
                    .any(|entry| cwd.starts_with(&entry.root) || entry.root.starts_with(&cwd))
                {
                    return Err("Wait for running tasks in this workspace before rewinding.".into());
                }
                session.resume(&chat_id, &cwd, store.permission_mode())?;
                let thread = session.wire.read_chat(&chat_id)?;
                if thread["historyMode"] != "paginated" {
                    return Err("This chat’s history format does not support rewind.".into());
                }
                let turns = thread["turns"]
                    .as_array()
                    .ok_or("Codex did not return the chat history.")?;
                let index = turns
                    .iter()
                    .position(|turn| turn["id"] == turn_id)
                    .ok_or("This message is no longer in the chat.")?;
                if !turns[index]["items"]
                    .as_array()
                    .is_some_and(|items| items.iter().any(|item| item["type"] == "userMessage"))
                {
                    return Err("Rewind must start at a user message.".into());
                }
                let removed: Vec<_> = turns[index..]
                    .iter()
                    .map(|turn| {
                        turn["id"]
                            .as_str()
                            .filter(|_| turn["status"] != "inProgress")
                            .map(str::to_owned)
                            .ok_or_else(|| "Wait for the chat to finish before rewinding.".into())
                    })
                    .collect::<Result<_>>()?;
                let storage = store.rewind_dir()?;
                let plan = rewind::Rewind::prepare(&storage, &cwd, &chat_id, &removed)?;
                plan.apply()?;
                if let Err(error) = session.wire.request(
                    "thread/revert",
                    json!({
                        "threadId": chat_id, "beforeTurnId": turn_id
                    }),
                ) {
                    let already_rewound = error.starts_with("Codex did not respond")
                        && session.wire.read_chat(&chat_id).is_ok_and(|current| {
                            current["turns"]
                                .as_array()
                                .is_some_and(|turns| turns.iter().all(|turn| turn["id"] != turn_id))
                        });
                    if !already_rewound {
                        return Err(match plan.undo() {
                            Ok(()) => error,
                            Err(restore) => {
                                format!("{error} Could not restore all files: {restore}")
                            }
                        });
                    }
                }
                if let Err(error) = rewind::discard(&storage, &chat_id, &removed) {
                    eprintln!("Could not discard reverted checkpoints: {error}");
                }
                Ok(json!({ "removedTurnIds": removed, "paths": plan.paths().collect::<Vec<_>>() }))
            }
            Action::Steer {
                chat_id,
                turn_id,
                text,
                images,
                skills,
                client_id,
            } => {
                let chat = store.chat(&chat_id)?;
                if chat.archived {
                    return Err("Restore this chat before sending a message.".into());
                }
                let mut input = chat_images::turn_input(text, images)?;
                let cwd = files::root(&store.workspace_dir(chat.project_id.as_deref())?)?;
                let session = self.running_session(&chat.account_id)?;
                input.extend(session.wire.skill_inputs(&cwd, skills)?);
                session.wire.request(
                    "turn/steer",
                    json!({
                        "threadId": chat_id, "expectedTurnId": turn_id,
                        "clientUserMessageId": client_id, "input": input
                    }),
                )
            }
            Action::Interrupt { chat_id, turn_id } => {
                let chat = store.chat(&chat_id)?;
                let session = self.running_session(&chat.account_id)?;
                session.wire.request(
                    "turn/interrupt",
                    json!({ "threadId": chat_id, "turnId": turn_id }),
                )
            }
            Action::Approve {
                account_id,
                request_id,
                accepted,
                answers,
            } => {
                let session = self.session(app, store, &account_id)?;
                session.wire.answer(&request_id, accepted, answers)?;
                Ok(Value::Null)
            }
        }
    }

    fn running_session(&self, account_id: &str) -> Result<Arc<Session>> {
        self.sessions
            .lock()
            .unwrap()
            .get(account_id)
            .filter(|session| session.wire.alive.load(Ordering::Acquire))
            .cloned()
            .ok_or_else(|| "The Codex session is closed.".into())
    }
}

fn differs(old: Option<&str>, new: Option<&str>) -> bool {
    matches!((old, new), (Some(old), Some(new)) if old != new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subscribers_receive_the_original_ordered_event_payloads() {
        let events = Events::default();
        let mut first = events.subscribe();
        let mut second = events.subscribe();
        for id in [json!(17), json!("request-b")] {
            let params = json!({"threadId": "thread"});
            let expected = json!({
                "accountId": "profile",
                "method": "item/tool/requestUserInput",
                "params": params,
                "requestId": id
            });
            events.emit("profile", "item/tool/requestUserInput", &params, &id);
            assert_eq!(first.try_recv().unwrap(), expected);
            assert_eq!(second.try_recv().unwrap(), expected);
        }
        drop(first);
        events.emit("profile", "connection/closed", &Value::Null, &Value::Null);
        assert_eq!(second.try_recv().unwrap()["method"], "connection/closed");
    }

    #[test]
    fn permission_modes_keep_approval_and_sandbox_independent() {
        let project = Path::new("/test/project");
        assert_eq!(PermissionMode::Ask.approval_policy(), "on-request");
        assert_eq!(PermissionMode::Ask.reviewer(), "user");
        assert_eq!(PermissionMode::Auto.approval_policy(), "on-request");
        assert_eq!(PermissionMode::Auto.reviewer(), "auto_review");
        let sandbox = PermissionMode::Auto.turn_sandbox(project);
        assert_eq!(sandbox["type"], "workspaceWrite");
        assert_eq!(sandbox["writableRoots"], json!([project]));
        assert_eq!(sandbox["networkAccess"], false);
        assert_eq!(PermissionMode::Full.approval_policy(), "never");
        assert_eq!(PermissionMode::Full.sandbox(), "danger-full-access");
        assert_eq!(
            PermissionMode::Full.turn_sandbox(project)["type"],
            "dangerFullAccess"
        );
    }

    #[test]
    fn chat_timeline_keeps_public_phases_and_tool_output() {
        let mut turn = json!({
            "status": "completed",
            "items": [
                {"id": "thought", "type": "reasoning", "content": ["private"]},
                {"id": "comment", "type": "agentMessage", "phase": "commentary", "text": "Checking."},
                {"id": "tool", "type": "mcpToolCall", "tool": "search", "result": {"blob": "unused"}},
                {"id": "command", "type": "commandExecution", "aggregatedOutput": "Finished."},
                {"id": "final", "type": "agentMessage", "phase": "final_answer", "text": "Done."}
            ]
        });
        keep_display_items(&mut turn);
        assert_eq!(turn["items"].as_array().unwrap().len(), 4);
        assert_eq!(turn["items"][0]["phase"], "commentary");
        assert_eq!(turn["items"][1]["tool"], "search");
        assert!(turn["items"][1].get("result").is_none());
        assert_eq!(turn["items"][2]["aggregatedOutput"], "Finished.");
        assert_eq!(turn["items"][3]["phase"], "final_answer");
    }
}
