use crate::store::{Chat, Result, Store};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, Metadata};
use std::io::{self, BufRead, BufReader};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Copy, Default, Deserialize, Serialize, Eq, PartialEq, Hash)]
#[serde(default, rename_all(serialize = "camelCase"))]
pub struct Tokens {
    pub total_tokens: u64,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_output_tokens: u64,
}

impl Tokens {
    fn add(&mut self, other: Self) {
        self.total_tokens = self.total_tokens.saturating_add(other.total_tokens);
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.cached_input_tokens = self
            .cached_input_tokens
            .saturating_add(other.cached_input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
        self.reasoning_output_tokens = self
            .reasoning_output_tokens
            .saturating_add(other.reasoning_output_tokens);
    }

    fn since(self, before: Self) -> Self {
        Self {
            total_tokens: self.total_tokens.saturating_sub(before.total_tokens),
            input_tokens: self.input_tokens.saturating_sub(before.input_tokens),
            cached_input_tokens: self
                .cached_input_tokens
                .saturating_sub(before.cached_input_tokens),
            output_tokens: self.output_tokens.saturating_sub(before.output_tokens),
            reasoning_output_tokens: self
                .reasoning_output_tokens
                .saturating_sub(before.reasoning_output_tokens),
        }
    }
}

#[derive(Deserialize)]
struct RolloutLine {
    timestamp: String,
    #[serde(flatten)]
    entry: RolloutEntry,
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
enum RolloutEntry {
    SessionMeta(Box<SessionMeta>),
    TokenUsageRecord(ResponseUsage),
    TurnContext(TurnContext),
    EventMsg(RolloutEvent),
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct SessionMeta {
    id: String,
    #[serde(default)]
    source: Value,
    originator: Option<String>,
    parent_thread_id: Option<String>,
    agent_nickname: Option<String>,
    agent_role: Option<String>,
    forked_from_id: Option<String>,
}

impl SessionMeta {
    fn spawned(&self) -> &Value {
        &self.source["subagent"]["thread_spawn"]
    }

    fn parent(&self) -> Option<&str> {
        self.parent_thread_id
            .as_deref()
            .or_else(|| self.spawned()["parent_thread_id"].as_str())
    }

    fn agent_name(&self) -> Option<&str> {
        self.agent_nickname
            .as_deref()
            .or_else(|| self.spawned()["agent_nickname"].as_str())
    }

    fn role(&self) -> Option<&str> {
        self.agent_role
            .as_deref()
            .or_else(|| self.spawned()["agent_role"].as_str())
            .or_else(|| self.spawned()["agent_type"].as_str())
            .or_else(|| self.source["subagent"].as_str())
    }
}

#[derive(Deserialize)]
struct ResponseUsage {
    thread_id: String,
    turn_id: String,
    root_turn_id: Option<String>,
    response_id: String,
    model: Option<String>,
    usage: Tokens,
}

#[derive(Deserialize)]
struct TurnContext {
    turn_id: Option<String>,
    model: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum RolloutEvent {
    #[serde(alias = "turn_started")]
    TaskStarted {
        turn_id: Option<String>,
        root_turn_id: Option<String>,
    },
    TokenCount {
        thread_id: Option<String>,
        turn_id: Option<String>,
        root_turn_id: Option<String>,
        info: Option<LegacyUsage>,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct LegacyUsage {
    total_token_usage: Option<Tokens>,
    last_token_usage: Option<Tokens>,
}

impl LegacyUsage {
    fn advance(self, previous: &mut Tokens) -> Tokens {
        let before = *previous;
        let Some(current) = self.total_token_usage else {
            // Keep the baseline in sync if only the latest sample is available.
            let delta = self.last_token_usage.unwrap_or_default();
            previous.add(delta);
            return delta;
        };
        *previous = current;
        if current.total_tokens == 0 || current.total_tokens == before.total_tokens {
            Tokens::default()
        } else if current.total_tokens < before.total_tokens
            || current.input_tokens < before.input_tokens
            || current.output_tokens < before.output_tokens
        {
            self.last_token_usage.unwrap_or(current)
        } else {
            current.since(before)
        }
    }
}

enum Identity {
    Response(String),
    Counter(Tokens),
}

struct Sample {
    identity: Identity,
    timestamp: String,
    turn: Option<String>,
    root: Option<String>,
    model: Option<String>,
    tokens: Tokens,
}

#[derive(Default)]
struct Rollout {
    meta: Option<SessionMeta>,
    start: String,
    samples: Vec<Sample>,
}

type DailyTokens = BTreeMap<(String, Option<String>), Tokens>;

fn utc_day(timestamp: &str) -> Option<&str> {
    let (date, time) = timestamp.split_once('T')?;
    let bytes = date.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !time.ends_with('Z')
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
    {
        return None;
    }
    let year: u32 = date[..4].parse().ok()?;
    let month: u32 = date[5..7].parse().ok()?;
    let day: u32 = date[8..].parse().ok()?;
    let max_day = match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return None,
    };
    (1..=max_day).contains(&day).then_some(date)
}

fn read_rollout(path: &Path) -> io::Result<Rollout> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut rollout = Rollout::default();
    let mut legacy_total = Tokens::default();
    let mut context: Option<TurnContext> = None;
    let mut current_turn = None;
    let mut root_turn = None;

    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        // Avoid decoding message bodies. Only usage events and attribution metadata matter here.
        if ![
            "\"session_meta\"",
            "\"turn_context\"",
            "\"token_usage_record\"",
            "\"token_count\"",
            "\"task_started\"",
            "\"turn_started\"",
        ]
        .iter()
        .any(|marker| line.contains(marker))
        {
            continue;
        }
        let Ok(line) = serde_json::from_str::<RolloutLine>(&line) else {
            continue;
        };
        if utc_day(&line.timestamp).is_none() {
            continue;
        }

        match line.entry {
            RolloutEntry::SessionMeta(meta) if rollout.meta.is_none() => {
                // Stop at the header for other clients, before parsing their messages.
                if meta
                    .originator
                    .as_deref()
                    .is_some_and(|origin| origin != "kraiven")
                {
                    break;
                }
                rollout.start = line.timestamp;
                rollout.meta = Some(*meta);
            }
            RolloutEntry::TurnContext(turn) => {
                if turn.turn_id.is_some() && turn.turn_id != current_turn {
                    root_turn = None;
                    current_turn.clone_from(&turn.turn_id);
                }
                context = Some(turn);
            }
            RolloutEntry::EventMsg(RolloutEvent::TaskStarted {
                turn_id,
                root_turn_id,
            }) => {
                root_turn = root_turn_id;
                if turn_id.is_some() && current_turn != turn_id {
                    current_turn = turn_id;
                    context = None;
                }
            }
            RolloutEntry::TokenUsageRecord(record) => {
                if !rollout
                    .meta
                    .as_ref()
                    .is_some_and(|meta| meta.id == record.thread_id)
                {
                    continue;
                }
                if !record.response_id.is_empty() && record.usage.total_tokens > 0 {
                    rollout.samples.push(Sample {
                        identity: Identity::Response(record.response_id),
                        timestamp: line.timestamp,
                        turn: Some(record.turn_id),
                        root: record.root_turn_id,
                        model: record
                            .model
                            .or_else(|| context.as_ref().and_then(|turn| turn.model.clone())),
                        tokens: record.usage,
                    });
                }
            }
            RolloutEntry::EventMsg(RolloutEvent::TokenCount {
                thread_id,
                turn_id,
                root_turn_id,
                info: Some(info),
            }) => {
                let Some(meta) = &rollout.meta else { continue };
                let fork = meta.forked_from_id.is_some();
                let first = legacy_total.total_tokens == 0;
                let last = info.last_token_usage;
                let mut delta = info.advance(&mut legacy_total);
                // Advance through copied counters even when they predate the fork.
                if thread_id.as_ref().is_some_and(|id| id != &meta.id)
                    || (fork && line.timestamp < rollout.start)
                {
                    continue;
                }
                // A fork can open with a partially replayed total. Only the
                // latest increment can belong to its first new response.
                if fork && first {
                    if let Some(last) = last.filter(|last| last.total_tokens < delta.total_tokens) {
                        delta = last;
                    }
                }
                if delta.total_tokens > 0 {
                    let same_turn = turn_id.is_none() || turn_id == current_turn;
                    rollout.samples.push(Sample {
                        identity: Identity::Counter(legacy_total),
                        timestamp: line.timestamp,
                        root: root_turn_id.or_else(|| root_turn.clone().filter(|_| same_turn)),
                        turn: turn_id.or_else(|| current_turn.clone()),
                        model: context
                            .as_ref()
                            .filter(|_| same_turn)
                            .and_then(|turn| turn.model.clone()),
                        tokens: delta,
                    });
                }
            }
            _ => {}
        }
    }
    Ok(rollout)
}

type Threads<'a> = HashMap<&'a str, Vec<&'a Rollout>>;

#[derive(Default)]
struct ThreadUsage {
    daily: DailyTokens,
    untracked: bool,
}

fn thread_usage(
    revisions: &[&Rollout],
    turns: &HashSet<String>,
    threads: &Threads<'_>,
) -> ThreadUsage {
    let mut usage = ThreadUsage::default();
    let mut recorded = HashSet::new();
    let mut responses = HashMap::new();
    let mut counters = HashSet::new();
    let mut inherited = HashSet::new();
    for file in revisions {
        if let Some(parent) = file.meta.as_ref().and_then(|m| m.forked_from_id.as_deref()) {
            if let Some(history) = threads.get(parent) {
                inherited.extend(
                    history
                        .iter()
                        .flat_map(|r| &r.samples)
                        .filter_map(|s| s.turn.as_deref()),
                );
            }
        }
        for sample in &file.samples {
            if let Identity::Response(id) = &sample.identity {
                recorded.extend(sample.turn.as_deref());
                if !sample.owned(turns) {
                    usage.untracked = true;
                    continue;
                }
                // A replay can land in a different day/model bucket.
                let original = responses.entry(id).or_insert(sample);
                if sample.timestamp < original.timestamp
                    || (sample.timestamp == original.timestamp
                        && original.model.is_none()
                        && sample.model.is_some())
                {
                    *original = sample;
                }
            }
        }
    }
    for sample in responses.values() {
        sample.add_to(&mut usage.daily);
    }
    for sample in revisions.iter().flat_map(|r| &r.samples) {
        let Identity::Counter(total) = &sample.identity else {
            continue;
        };
        if !sample.owned(turns) {
            usage.untracked = true;
            continue;
        }
        let turn = sample.turn.as_deref();
        if turn.map_or(!recorded.is_empty(), |id| {
            inherited.contains(id) || recorded.contains(id)
        }) {
            continue;
        }
        // Without response IDs, identical samples in copied prefixes share
        // their original timestamp, turn, cumulative counters and increment.
        if counters.insert((turn, &sample.timestamp, total, sample.tokens)) {
            sample.add_to(&mut usage.daily);
        }
    }
    usage
}

impl Sample {
    fn owned(&self, turns: &HashSet<String>) -> bool {
        self.turn
            .iter()
            .chain(&self.root)
            .any(|id| turns.contains(id))
    }

    fn add_to(&self, daily: &mut DailyTokens) {
        // Only timestamps validated by utc_day enter the cache.
        daily
            .entry((self.timestamp[..10].into(), self.model.clone()))
            .or_default()
            .add(self.tokens);
    }
}

type FileId = (u64, u64);

struct CachedRollout {
    length: u64,
    changed: (i64, i64),
    modified: (i64, i64),
    rollout: Rollout,
}

#[derive(Default)]
pub struct UsageIndex {
    files: Mutex<HashMap<FileId, CachedRollout>>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageReport {
    pub rows: Vec<UsageRow>,
    pub unreadable: usize,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageRow {
    pub date: String,
    pub account_id: String,
    pub project_id: Option<String>,
    pub chat_id: String,
    pub thread_id: String,
    pub subagent: bool,
    pub agent_name: Option<String>,
    pub agent_role: Option<String>,
    pub model: Option<String>,
    pub tokens: Tokens,
}

impl UsageIndex {
    pub fn report(&self, store: &Store) -> Result<UsageReport> {
        let data = store.snapshot();
        let mut files = self.files.lock().unwrap();
        let mut present = HashSet::new();
        let mut report = UsageReport {
            rows: Vec::new(),
            unreadable: 0,
        };

        let chat_map: HashMap<_, _> = data
            .chats
            .iter()
            .map(|chat| (chat.id.as_str(), chat))
            .collect();
        let mut turns = HashSet::new();
        for account in &data.accounts {
            let profile = store.profile_dir(&account.id)?;
            turns.extend(crate::history::turns(&profile)?);
        }
        let mut candidates = Vec::new();
        let mut directories = HashSet::new();
        if !chat_map.is_empty() {
            for folder in crate::history::SESSION_DIRS {
                find_rollouts(
                    &store.history_home.join(folder),
                    &mut directories,
                    &mut candidates,
                    &mut report.unreadable,
                );
            }
        }

        // Stable path order also breaks ties between revisions with identical headers.
        let mut ordered = Vec::new();
        candidates.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        for (path, metadata) in &candidates {
            let id = (metadata.dev(), metadata.ino());
            if !present.insert(id) {
                continue;
            }
            ordered.push(id);
            let changed = (metadata.ctime(), metadata.ctime_nsec());
            let modified = (metadata.mtime(), metadata.mtime_nsec());
            if files.get(&id).is_some_and(|cache| {
                cache.length == metadata.len()
                    && cache.modified == modified
                    && cache.changed == changed
            }) {
                continue;
            }
            match read_rollout(path) {
                Ok(rollout) => {
                    files.insert(
                        id,
                        CachedRollout {
                            length: metadata.len(),
                            changed,
                            modified,
                            rollout,
                        },
                    );
                }
                Err(_) => {
                    files.remove(&id);
                    report.unreadable += 1;
                }
            }
        }
        files.retain(|id, _| present.contains(id));

        let mut threads = Threads::new();
        for cache in ordered.iter().filter_map(|id| files.get(id)) {
            if let Some(meta) = &cache.rollout.meta {
                threads.entry(&meta.id).or_default().push(&cache.rollout);
            }
        }
        for revisions in threads.values_mut() {
            revisions.sort_by_key(|r| &r.start);
        }
        for (&thread_id, revisions) in &threads {
            let Some(chat) = find_chat(thread_id, &threads, &chat_map) else {
                continue;
            };
            let meta = revisions[0].meta.as_ref().unwrap();
            let usage = thread_usage(revisions, &turns, &threads);
            let subagent = thread_id != chat.id;
            let row = |date: &str, model: Option<&str>, tokens| UsageRow {
                date: date.into(),
                account_id: chat.account_id.clone(),
                project_id: chat.project_id.clone(),
                chat_id: chat.id.clone(),
                thread_id: meta.id.clone(),
                subagent,
                agent_name: meta.agent_name().map(str::to_owned),
                agent_role: meta.role().map(str::to_owned),
                model: model.map(str::to_owned),
                tokens,
            };
            for ((date, model), tokens) in &usage.daily {
                report.rows.push(row(date, model.as_deref(), *tokens));
            }
            if usage.daily.is_empty() && subagent && !usage.untracked {
                report
                    .rows
                    .push(row(&revisions[0].start[..10], None, Tokens::default()));
            }
        }
        report.rows.sort_by(|left, right| {
            left.date
                .cmp(&right.date)
                .then_with(|| left.thread_id.cmp(&right.thread_id))
                .then_with(|| left.model.cmp(&right.model))
        });
        Ok(report)
    }
}

fn find_chat<'a>(
    mut thread_id: &'a str,
    threads: &Threads<'a>,
    chats: &HashMap<&str, &'a Chat>,
) -> Option<&'a Chat> {
    let mut visited = HashSet::new();
    while visited.insert(thread_id) {
        if let Some(chat) = chats.get(thread_id) {
            return Some(chat);
        }
        thread_id = threads
            .get(thread_id)?
            .iter()
            .find_map(|r| r.meta.as_ref()?.parent())?;
    }
    None
}

fn find_rollouts(
    path: &Path,
    directories: &mut HashSet<FileId>,
    candidates: &mut Vec<(PathBuf, Metadata)>,
    unreadable: &mut usize,
) {
    match path.metadata() {
        Ok(metadata)
            if metadata.is_dir() && directories.insert((metadata.dev(), metadata.ino())) => {}
        Ok(_) => return,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(_) => {
            *unreadable += 1;
            return;
        }
    }
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(_) => {
            *unreadable += 1;
            return;
        }
    };

    for entry in entries {
        let Ok(entry) = entry else {
            *unreadable += 1;
            continue;
        };
        let path = entry.path();
        let Ok(metadata) = fs::metadata(&path) else {
            *unreadable += 1;
            continue;
        };
        if metadata.is_dir() {
            find_rollouts(&path, directories, candidates, unreadable);
        } else if metadata.is_file()
            && path.extension().is_some_and(|ext| ext == "jsonl")
            && entry.file_name().to_string_lossy().starts_with("rollout-")
        {
            candidates.push((path, metadata));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Account, Chat};
    use serde_json::json;
    use std::io::Write;

    fn usage(total: u64) -> Value {
        json!({
            "total_tokens": total,
            "input_tokens": total - 10,
            "cached_input_tokens": 7,
            "output_tokens": 10,
            "reasoning_output_tokens": 3
        })
    }

    fn envelope(date: &str, ty: &str, payload: Value) -> Value {
        json!({ "timestamp": format!("{date}T10:00:00.000Z"), "type": ty, "payload": payload })
    }

    fn response(date: &str, thread: &str, turn: &str, id: &str, total: u64) -> Value {
        envelope(
            date,
            "token_usage_record",
            json!({
                "thread_id": thread, "turn_id": turn, "response_id": id, "model": "codex-test", "usage": usage(total)
            }),
        )
    }

    fn append(path: &Path, entries: &[Value]) {
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        for entry in entries {
            writeln!(file, "{entry}").unwrap();
        }
    }

    #[test]
    fn sums_responses_by_day_without_counting_legacy_echoes_or_replays() {
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("rollout-test.jsonl");
        let first = "2026-12-12";
        let second = "2026-12-13";
        append(
            &log,
            &[
                envelope(first, "session_meta", json!({ "id": "root" })),
                envelope(
                    first,
                    "turn_context",
                    json!({ "turn_id": "old", "model": "codex-old" }),
                ),
                envelope(
                    first,
                    "event_msg",
                    json!({
                        "type": "token_count",
                        "info": { "total_token_usage": usage(100), "last_token_usage": usage(100) }
                    }),
                ),
                envelope(
                    second,
                    "event_msg",
                    json!({ "type": "task_started", "turn_id": "new" }),
                ),
                response(second, "root", "new", "response-1", 125),
                response(second, "root", "new", "response-1", 125),
                response(second, "different-thread", "new", "copied", 800),
                envelope(
                    second,
                    "event_msg",
                    json!({
                        "type": "token_count",
                        "info": { "total_token_usage": usage(225), "last_token_usage": usage(125) }
                    }),
                ),
            ],
        );
        let file = read_rollout(&log).unwrap();
        let parsed = thread_usage(
            &[&file],
            &HashSet::from(["old".into(), "new".into()]),
            &Threads::new(),
        );
        assert_eq!(parsed.daily.len(), 2);
        let old = parsed
            .daily
            .get(&(first.into(), Some("codex-old".into())))
            .unwrap();
        let new = parsed
            .daily
            .get(&(second.into(), Some("codex-test".into())))
            .unwrap();
        assert_eq!((old.total_tokens, new.total_tokens), (100, 125));
        assert_eq!(
            (new.cached_input_tokens, new.reasoning_output_tokens),
            (7, 3)
        );
        assert!(utc_day("2024-02-29T10:00:00Z").is_some());
        assert!(utc_day("2026-02-29T10:00:00Z").is_none());
    }

    #[test]
    fn attributes_nested_subagents_and_reuses_history_across_refreshes() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(folder.path().into()).unwrap();
        let account_id = uuid::Uuid::new_v4().to_string();
        let other_id = uuid::Uuid::new_v4().to_string();
        let day = "2026-12-14";
        store
            .update(|data| {
                for id in [&account_id, &other_id] {
                    data.accounts.push(Account {
                        id: id.clone(),
                        label: id.clone(),
                        email: None,
                        user_id: None,
                        workspace: None,
                    });
                }
                data.chats.push(Chat {
                    id: "main".into(),
                    project_id: Some("project-a".into()),
                    account_id: account_id.clone(),
                    title: "Test".into(),
                    archived: false,
                    settings: Default::default(),
                });
                Ok(())
            })
            .unwrap();
        let home = store.profile_path(&account_id).unwrap();
        let sessions = home.join("sessions/2026/12/14");
        let archived = home.join("archived_sessions");
        fs::create_dir_all(&sessions).unwrap();
        fs::create_dir_all(&archived).unwrap();
        let main = sessions.join("rollout-main.jsonl");
        let child = archived.join("rollout-child.jsonl");
        append(
            &main,
            &[
                envelope(day, "session_meta", json!({ "id": "main" })),
                response(day, "main", "turn", "root-response", 120),
            ],
        );
        fs::copy(&main, archived.join("rollout-main-copy.jsonl")).unwrap();
        append(
            &child,
            &[
                envelope(
                    day,
                    "session_meta",
                    json!({
                        "id": "child", "source": { "subagent": { "thread_spawn": {
                            "parent_thread_id": "main", "agent_nickname": "Ada", "agent_role": "explorer"
                        }}}
                    }),
                ),
                response(day, "child", "turn", "child-response", 80),
            ],
        );
        append(
            &sessions.join("rollout-grandchild.jsonl"),
            &[
                envelope(
                    day,
                    "session_meta",
                    json!({ "id": "grandchild", "parent_thread_id": "child" }),
                ),
                response(day, "grandchild", "turn", "grandchild-response", 60),
            ],
        );
        append(
            &sessions.join("rollout-unrelated.jsonl"),
            &[
                envelope(day, "session_meta", json!({ "id": "unrelated" })),
                response(day, "unrelated", "turn", "unrelated-response", 950),
            ],
        );
        let other_sessions = store.profile_dir(&other_id).unwrap().join("sessions");
        let index = UsageIndex::default();
        index.report(&store).unwrap();
        assert!(other_sessions
            .join("2026/12/14/rollout-main.jsonl")
            .exists());
        append(
            &main,
            &[response(day, "main", "external", "other-client", 1000)],
        );
        append(
            &child,
            &[response(
                day,
                "child",
                "external-agent",
                "other-agent",
                1000,
            )],
        );

        for _ in 0..2 {
            let report = index.report(&store).unwrap();
            assert_eq!(report.rows.len(), 3);
            assert_eq!(
                report
                    .rows
                    .iter()
                    .map(|row| row.tokens.total_tokens)
                    .sum::<u64>(),
                260
            );
            assert!(report.rows.iter().all(|row| row.account_id == account_id
                && row.project_id.as_deref() == Some("project-a")));
            let child = report
                .rows
                .iter()
                .find(|row| row.thread_id == "child")
                .unwrap();
            assert_eq!(child.agent_name.as_deref(), Some("Ada"));
            assert!(child.subagent);
            assert_eq!(child.chat_id, "main");
        }
        append(
            &child,
            &[response(day, "child", "turn-2", "child-response-2", 140)],
        );
        // The file can appear before Kraiven receives turn/started.
        assert_eq!(
            index
                .report(&store)
                .unwrap()
                .rows
                .iter()
                .map(|row| row.tokens.total_tokens)
                .sum::<u64>(),
            260
        );
        crate::history::record_turn(&home, "turn-2").unwrap();
        let refreshed = index.report(&store).unwrap();
        assert_eq!(
            refreshed
                .rows
                .iter()
                .map(|row| row.tokens.total_tokens)
                .sum::<u64>(),
            400
        );
    }

    fn workspace() -> (tempfile::TempDir, Store, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(folder.path().into()).unwrap();
        for (chat, project) in [("main", "a"), ("other", "b")] {
            let id = uuid::Uuid::new_v4().to_string();
            store
                .update(|data| {
                    data.accounts.push(Account {
                        id: id.clone(),
                        label: project.into(),
                        email: None,
                        user_id: None,
                        workspace: None,
                    });
                    data.chats.push(Chat {
                        id: chat.into(),
                        project_id: Some(project.into()),
                        account_id: id.clone(),
                        title: chat.into(),
                        archived: chat == "other",
                        settings: Default::default(),
                    });
                    Ok(())
                })
                .unwrap();
            let profile = store.profile_dir(&id).unwrap();
            crate::history::record_turn(&profile, chat).unwrap();
        }
        let sessions = store.history_home.join("sessions");
        (folder, store, sessions)
    }

    #[test]
    fn unions_revisions_before_bucketing_and_refreshes_only_changed_files() {
        let (_folder, store, sessions) = workspace();
        let index = UsageIndex::default();
        let first = "2026-01-01";
        let last = "2026-01-02";
        let meta = envelope(first, "session_meta", json!({"id":"main"}));
        let shared = response(first, "main", "main", "shared", 50);
        let original = sessions.join("rollout-main.jsonl");
        append(
            &original,
            &[
                meta.clone(),
                shared.clone(),
                shared.clone(),
                response(first, "main", "main", "old", 100),
            ],
        );
        let total = || {
            index
                .report(&store)
                .unwrap()
                .rows
                .iter()
                .map(|r| r.tokens.total_tokens)
                .sum::<u64>()
        };
        assert_eq!(total(), 150);
        let archived = store.history_home.join("archived_sessions");
        fs::hard_link(&original, archived.join("rollout-hard.jsonl")).unwrap();
        std::os::unix::fs::symlink(&original, sessions.join("rollout-link.jsonl")).unwrap();
        let revision = archived.join("rollout-main_revision.jsonl");
        let mut new = response(last, "main", "main", "new", 200);
        new["payload"]["model"] = json!("next");
        append(&revision, &[meta.clone(), shared.clone(), new.clone()]);
        assert_eq!(total(), 350);
        assert_eq!(index.files.lock().unwrap().len(), 2);
        let third = sessions.join("rollout-main_third.jsonl");
        append(
            &third,
            &[
                meta.clone(),
                shared,
                new,
                response(last, "main", "main", "third", 300),
                response(last, "main", "external", "foreign", 900),
            ],
        );
        append(
            &archived.join("rollout-other.jsonl"),
            &[
                envelope(last, "session_meta", json!({"id":"other"})),
                response(last, "other", "other", "fourth", 400),
            ],
        );
        let report = index.report(&store).unwrap();
        assert_eq!(report.rows.len(), 4);
        let accounts = store.snapshot().accounts;
        let buckets: Vec<_> = report
            .rows
            .iter()
            .map(|r| {
                let i = usize::from(r.chat_id == "other");
                assert_eq!(r.account_id, accounts[i].id);
                assert_eq!(r.project_id.as_ref().unwrap(), &accounts[i].label);
                (
                    r.date.as_str(),
                    r.model.as_deref().unwrap(),
                    r.tokens.total_tokens,
                )
            })
            .collect();
        assert_eq!(
            buckets,
            [
                (first, "codex-test", 150),
                (last, "codex-test", 300),
                (last, "next", 200),
                (last, "codex-test", 400)
            ]
        );
        for _ in 0..3 {
            assert_eq!(
                serde_json::to_value(index.report(&store).unwrap()).unwrap(),
                serde_json::to_value(&report).unwrap()
            );
        }
        fs::remove_file(revision).unwrap();
        assert_eq!(total(), 1050);
        fs::write(&third, b"").unwrap();
        assert_eq!(total(), 550);
        append(
            &third,
            &[meta.clone(), response(last, "main", "main", "added", 100)],
        );
        assert_eq!(total(), 650);
        let replacement = sessions.join("replacement");
        append(
            &replacement,
            &[meta, response(last, "main", "main", "added", 200)],
        );
        fs::rename(replacement, third).unwrap();
        assert_eq!(total(), 750);
    }

    #[test]
    fn keeps_original_response_context_through_symlinks_and_replays() {
        let (folder, store, sessions) = workspace();
        let day = "2026-01-01";
        let later = "2026-01-02";
        let target = folder.path().join("original.jsonl");
        let mut original = response(day, "main", "main", "same", 100);
        original["payload"]["model"] = Value::Null;
        append(
            &target,
            &[
                envelope(day, "session_meta", json!({"id":"main"})),
                envelope(
                    day,
                    "turn_context",
                    json!({"turn_id":"main","model":"original"}),
                ),
                original,
            ],
        );
        std::os::unix::fs::symlink(&target, sessions.join("rollout-z.jsonl")).unwrap();
        std::os::unix::fs::symlink(&sessions, sessions.join("cycle")).unwrap();
        append(
            &sessions.join("rollout-a.jsonl"),
            &[
                envelope(day, "session_meta", json!({"id":"main"})),
                response(later, "main", "main", "same", 100),
                response(later, "main", "outside", "external", 500),
                response(later, "other", "main", "inherited", 200),
            ],
        );
        let report = UsageIndex::default().report(&store).unwrap();
        assert_eq!(report.unreadable, 0);
        assert_eq!(report.rows.len(), 1);
        let row = &report.rows[0];
        assert_eq!(row.date, day);
        assert_eq!(row.model.as_deref(), Some("original"));
        assert_eq!(row.tokens.total_tokens, 100);
    }

    fn counter(day: &str, total: Option<u64>, last: Option<u64>) -> Value {
        envelope(
            day,
            "event_msg",
            json!({"type":"token_count","info":{
                "total_token_usage":total.map(usage),"last_token_usage":last.map(usage)
            }}),
        )
    }

    #[test]
    fn reconciles_legacy_prefixes_resets_and_modern_turns_across_files() {
        let (_folder, store, sessions) = workspace();
        let day = "2026-01-01";
        let meta = envelope(day, "session_meta", json!({"id":"main"}));
        let mut prefix = vec![
            meta.clone(),
            envelope(day, "turn_context", json!({"turn_id":"main","model":"old"})),
            counter(day, Some(100), Some(100)),
            counter(day, Some(100), Some(100)),
            envelope(day, "event_msg", json!({"type":"token_count","info":null})),
            counter(day, Some(140), None),
        ];
        let old = sessions.join("rollout-old.jsonl");
        append(&old, &prefix);
        append(&old, &[counter(day, Some(180), Some(40))]);
        prefix.extend([
            counter(day, Some(200), Some(60)),
            counter(day, Some(50), Some(20)),
            counter(day, None, Some(30)),
            counter(day, Some(100), Some(20)),
        ]);
        append(&sessions.join("rollout-new.jsonl"), &prefix);
        let index = UsageIndex::default();
        let total = || {
            index
                .report(&store)
                .unwrap()
                .rows
                .iter()
                .map(|r| r.tokens.total_tokens)
                .sum::<u64>()
        };
        assert_eq!(total(), 310);
        let modern = sessions.join("rollout-modern.jsonl");
        append(
            &modern,
            &[meta, response(day, "main", "main", "modern", 120)],
        );
        assert_eq!(total(), 120);
        fs::remove_file(modern).unwrap();
        assert_eq!(total(), 310);
    }

    #[test]
    fn fork_rejects_parent_history_and_accepts_owned_root_turn() {
        let (_folder, store, sessions) = workspace();
        let day = "2026-01-01";
        let mut owned = response(day, "other", "nested", "own", 70);
        owned["payload"]["root_turn_id"] = json!("other");
        append(
            &sessions.join("rollout-main.jsonl"),
            &[
                envelope(day, "session_meta", json!({"id":"main"})),
                envelope(day, "turn_context", json!({"turn_id":"main"})),
                counter(day, Some(100), Some(100)),
            ],
        );
        append(
            &sessions.join("rollout-fork.jsonl"),
            &[
                envelope(
                    day,
                    "session_meta",
                    json!({"id":"other","forked_from_id":"main"}),
                ),
                envelope(day, "turn_context", json!({"turn_id":"main"})),
                counter(day, Some(100), Some(100)),
                response(day, "main", "main", "copy", 100),
                envelope(day, "turn_context", json!({"turn_id":"other"})),
                counter(day, Some(160), Some(60)),
                owned,
            ],
        );
        let report = UsageIndex::default().report(&store).unwrap();
        assert_eq!(
            report
                .rows
                .iter()
                .map(|r| r.tokens.total_tokens)
                .collect::<Vec<_>>(),
            [100, 60, 70]
        );
        assert_eq!(
            report
                .rows
                .iter()
                .filter(|row| row.chat_id == "other")
                .map(|row| row.tokens.total_tokens)
                .sum::<u64>(),
            130
        );
    }
}
