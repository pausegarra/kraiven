use crate::store::{Chat, Result, Store};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, Metadata};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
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
        info: Option<LegacyUsage>,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct LegacyUsage {
    total_token_usage: Tokens,
    last_token_usage: Tokens,
}

#[derive(Default)]
struct Rollout {
    meta: Option<SessionMeta>,
    start_day: Option<String>,
    untracked: HashSet<String>,
    daily: BTreeMap<(String, Option<String>), Tokens>,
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

fn read_rollout(path: &Path, turns: &HashSet<String>) -> io::Result<Rollout> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut rollout = Rollout::default();
    let mut recorded_turns = HashSet::new();
    let mut response_ids = HashSet::new();
    let mut legacy: HashMap<Option<String>, DailyTokens> = HashMap::new();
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
        let Some(day) = utc_day(&line.timestamp) else {
            continue;
        };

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
                rollout.start_day = Some(day.into());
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
                if turn_id.is_some() {
                    current_turn = turn_id;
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
                let owned = turns.contains(&record.turn_id)
                    || record
                        .root_turn_id
                        .as_ref()
                        .is_some_and(|id| turns.contains(id));
                recorded_turns.insert(record.turn_id.clone());
                if !owned {
                    rollout.untracked.insert(record.turn_id);
                    rollout.untracked.extend(record.root_turn_id);
                    continue;
                }
                if record.usage.total_tokens > 0 && response_ids.insert(record.response_id) {
                    let model = record
                        .model
                        .or_else(|| context.as_ref().and_then(|turn| turn.model.clone()));
                    rollout
                        .daily
                        .entry((day.into(), model))
                        .or_default()
                        .add(record.usage);
                }
            }
            RolloutEntry::EventMsg(RolloutEvent::TokenCount { info: Some(info) }) => {
                let current = info.total_token_usage;
                let delta = if current.total_tokens == 0 {
                    Tokens::default()
                } else if current.total_tokens < legacy_total.total_tokens {
                    info.last_token_usage
                } else {
                    current.since(legacy_total)
                };
                legacy_total = current;
                if delta.total_tokens == 0 {
                    continue;
                }
                if !current_turn
                    .iter()
                    .chain(&root_turn)
                    .any(|id| turns.contains(id))
                {
                    rollout
                        .untracked
                        .extend(current_turn.iter().chain(&root_turn).cloned());
                    continue;
                }
                let model = context.as_ref().and_then(|turn| turn.model.clone());
                legacy
                    .entry(current_turn.clone())
                    .or_default()
                    .entry((day.into(), model))
                    .or_default()
                    .add(delta);
            }
            _ => {}
        }
    }

    // Copied fork history can contain the parent's legacy counters. Response records identify their owner.
    if !rollout
        .meta
        .as_ref()
        .is_some_and(|meta| meta.forked_from_id.is_some())
    {
        for (turn, days) in legacy {
            if turn.as_ref().map_or(!recorded_turns.is_empty(), |turn| {
                recorded_turns.contains(turn)
            }) {
                continue;
            }
            for (bucket, tokens) in days {
                rollout.daily.entry(bucket).or_default().add(tokens);
            }
        }
    }
    Ok(rollout)
}

struct CachedRollout {
    length: u64,
    modified: Option<SystemTime>,
    rollout: Rollout,
}

#[derive(Default)]
pub struct UsageIndex {
    files: Mutex<HashMap<PathBuf, CachedRollout>>,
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
        if !chat_map.is_empty() {
            for folder in crate::history::SESSION_DIRS {
                find_rollouts(
                    &store.history_home.join(folder),
                    &mut candidates,
                    &mut report.unreadable,
                );
            }
        }

        for (path, metadata) in &candidates {
            present.insert(path.clone());
            let modified = metadata.modified().ok();
            if files.get(path).is_some_and(|cache| {
                cache.length == metadata.len()
                    && cache.modified == modified
                    && cache.rollout.untracked.is_disjoint(&turns)
            }) {
                continue;
            }
            match read_rollout(path, &turns) {
                Ok(rollout) => {
                    files.insert(
                        path.clone(),
                        CachedRollout {
                            length: metadata.len(),
                            modified,
                            rollout,
                        },
                    );
                }
                Err(_) => {
                    files.remove(path);
                    report.unreadable += 1;
                }
            }
        }

        let mut threads: HashMap<&str, &CachedRollout> = HashMap::new();
        for (path, _) in &candidates {
            if let Some(cache) = files.get(path) {
                if let Some(meta) = &cache.rollout.meta {
                    let entry = threads.entry(&meta.id).or_insert(cache);
                    // Moving a session to the archive may briefly leave two copies.
                    if (cache.length, cache.modified) > (entry.length, entry.modified) {
                        *entry = cache;
                    }
                }
            }
        }
        for (&thread_id, cache) in &threads {
            let Some(chat) = find_chat(thread_id, &threads, &chat_map) else {
                continue;
            };
            let meta = cache.rollout.meta.as_ref().unwrap();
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
            for ((date, model), tokens) in &cache.rollout.daily {
                report.rows.push(row(date, model.as_deref(), *tokens));
            }
            if cache.rollout.daily.is_empty() && subagent && cache.rollout.untracked.is_empty() {
                if let Some(day) = &cache.rollout.start_day {
                    report.rows.push(row(day, None, Tokens::default()));
                }
            }
        }
        files.retain(|path, _| present.contains(path));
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
    threads: &HashMap<&str, &'a CachedRollout>,
    chats: &HashMap<&str, &'a Chat>,
) -> Option<&'a Chat> {
    let mut visited = HashSet::new();
    while visited.insert(thread_id) {
        if let Some(chat) = chats.get(thread_id) {
            return Some(chat);
        }
        thread_id = threads.get(thread_id)?.rollout.meta.as_ref()?.parent()?;
    }
    None
}

fn find_rollouts(path: &Path, candidates: &mut Vec<(PathBuf, Metadata)>, unreadable: &mut usize) {
    match path.symlink_metadata() {
        Ok(metadata) if metadata.is_dir() => {}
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
        let Ok(metadata) = entry.metadata() else {
            *unreadable += 1;
            continue;
        };
        let path = entry.path();
        if metadata.is_dir() {
            find_rollouts(&path, candidates, unreadable);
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
        let parsed = read_rollout(&log, &HashSet::from(["old".into(), "new".into()])).unwrap();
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
}
