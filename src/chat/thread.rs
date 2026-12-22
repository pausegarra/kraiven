use std::{
    collections::VecDeque,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};
use uuid::Uuid;

use super::{Message, queue::QueueEdit};

#[derive(Default)]
pub(super) struct Thread {
    pub turns: Vec<Turn>,
    pub queued: Option<Value>,
    pub follow_ups: VecDeque<Message>,
    pub queue_paused: bool,
    pub queue_edit: Option<QueueEdit>,
    pub sending_follow_up: Option<Uuid>,
    pub stop: StopState,
    pub active: Option<String>,
    pub approvals: Vec<Value>,
    pub error: Option<String>,
    pub history_error: Option<String>,
    pub loading: bool,
    pub loaded: bool,
    pub usage: Option<ContextUsage>,
}

#[derive(Default, PartialEq, Eq)]
pub(super) enum StopState {
    #[default]
    Idle,
    WhenStarted,
    Requested(String),
}

#[derive(Clone, Debug, Default)]
pub(super) struct Turn {
    pub data: Value,
    pub items: Vec<Value>,
    pub diff: String,
    pub plan: Vec<Value>,
    pub started: Option<u64>,
    pub finished: Option<u64>,
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(super) struct ContextUsage {
    pub used: u64,
    pub limit: Option<u64>,
}

impl ContextUsage {
    pub fn fraction(self) -> Option<f32> {
        let limit = self.limit.filter(|limit| *limit > 0)?;
        Some(self.used.min(limit) as f32 / limit as f32)
    }

    pub fn percentage(self) -> Option<u32> {
        self.fraction()
            .map(|fraction| (fraction * 100.).round() as u32)
    }
}

pub(super) fn values(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

pub(super) fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(super) fn error_message(error: &Value) -> Option<String> {
    error
        .as_str()
        .or_else(|| error["message"].as_str())
        .map(str::to_owned)
}

pub(super) fn user_text(item: &Value) -> String {
    values(&item["content"])
        .iter()
        .filter_map(|part| {
            (part["type"] == "text")
                .then(|| part["text"].as_str())
                .flatten()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn set_item(items: &mut Vec<Value>, incoming: &Value) {
    let Some(existing) = items.iter_mut().find(|item| {
        item["id"] == incoming["id"]
            || (!incoming["clientId"].is_null() && item["clientId"] == incoming["clientId"])
            || (incoming["type"] == "userMessage"
                && item["type"] == "userMessage"
                && !item["clientId"].is_null()
                && item["id"] == item["clientId"]
                && incoming["clientId"].is_null()
                && user_text(item) == user_text(incoming))
    }) else {
        items.push(incoming.clone());
        return;
    };
    if let (Some(existing), Some(incoming)) = (existing.as_object_mut(), incoming.as_object()) {
        for (key, value) in incoming {
            if (key == "text" && string(value).is_empty())
                || (key == "aggregatedOutput" && value.is_null())
                || (key == "changes" && values(value).is_empty())
            {
                continue;
            }
            existing.insert(key.clone(), value.clone());
        }
    }
}

impl Turn {
    fn blank(id: &str) -> Self {
        Self {
            data: json!({"id": id, "status": "inProgress"}),
            ..Self::default()
        }
    }

    fn merge(&mut self, incoming: &Value, queued: Option<Value>) {
        if let Some(queued) = queued {
            let existing = std::mem::replace(&mut self.items, vec![queued]);
            for item in &existing {
                set_item(&mut self.items, item);
            }
        }
        for item in values(&incoming["items"]) {
            set_item(&mut self.items, item);
        }
        if let (Some(data), Some(incoming)) = (self.data.as_object_mut(), incoming.as_object()) {
            for (key, value) in incoming {
                if key != "items" && !value.is_null() {
                    data.insert(key.clone(), value.clone());
                }
            }
        }
    }

    pub fn id(&self) -> &str {
        string(&self.data["id"])
    }
    pub fn status(&self) -> &str {
        string(&self.data["status"])
    }
}

impl Thread {
    pub fn follow_up_index(&self, id: Uuid) -> Option<usize> {
        self.follow_ups.iter().position(|message| message.id == id)
    }

    pub fn move_follow_up(&mut self, id: Uuid, offset: isize) {
        if let Some(index) = self.follow_up_index(id)
            && let Some(target) = index.checked_add_signed(offset)
            && let Some(neighbor) = self.follow_ups.get(target)
            && self.sending_follow_up != Some(id)
            && self.sending_follow_up != Some(neighbor.id)
        {
            self.follow_ups.swap(index, target);
        }
    }

    pub fn remove_follow_up(&mut self, id: Uuid) {
        if let Some(index) = self.follow_up_index(id) {
            self.follow_ups.remove(index);
            if self.follow_ups.is_empty() {
                self.queue_paused = false;
            }
        }
    }

    fn turn(&mut self, id: &str) -> &mut Turn {
        let index = self
            .turns
            .iter()
            .position(|turn| turn.id() == id)
            .unwrap_or_else(|| {
                self.turns.push(Turn::blank(id));
                self.turns.len() - 1
            });
        &mut self.turns[index]
    }

    pub fn hydrate(&mut self, history: &Value) {
        let mut saved = Vec::new();
        for incoming in values(&history["thread"]["turns"]) {
            let Some(id) = incoming["id"].as_str() else {
                continue;
            };
            let mut turn = Turn::blank(id);
            turn.merge(incoming, None);
            if let Some(live) = self.turns.iter().find(|turn| turn.id() == id) {
                turn.merge(&live.data, None);
                for item in &live.items {
                    set_item(&mut turn.items, item);
                }
                turn.diff.clone_from(&live.diff);
                turn.plan.clone_from(&live.plan);
                turn.started = live.started;
                turn.finished = live.finished;
            }
            saved.push(turn);
        }
        for live in std::mem::take(&mut self.turns) {
            if !saved.iter().any(|turn| turn.id() == live.id()) {
                saved.push(live);
            }
        }
        self.turns = saved;
        for approval in values(&history["approvals"]) {
            if !self
                .approvals
                .iter()
                .any(|existing| existing["requestId"] == approval["requestId"])
            {
                self.approvals.push(approval.clone());
            }
        }
        if self.active.is_none() {
            self.active = self
                .turns
                .iter()
                .rfind(|turn| turn.status() == "inProgress")
                .map(|turn| turn.id().to_owned());
        }
        self.loading = false;
        self.loaded = true;
        self.history_error = None;
    }

    pub fn start(&mut self, incoming: &Value) {
        let Some(id) = incoming["id"].as_str() else {
            return;
        };
        if self
            .turns
            .iter()
            .any(|turn| turn.id() == id && turn.status() != "inProgress")
        {
            return;
        }
        let queued = self.queued.take();
        let turn = self.turn(id);
        turn.merge(incoming, queued);
        turn.started.get_or_insert_with(now_ms);
        self.active = (turn.status() == "inProgress").then(|| id.to_owned());
        self.error = None;
    }

    pub fn disconnect(&mut self) {
        self.stop = StopState::Idle;
        self.queue_paused = !self.follow_ups.is_empty();
        if let Some(id) = self.active.take() {
            let turn = self.turn(&id);
            turn.data["status"] = json!("interrupted");
            turn.finished = Some(now_ms());
        }
        self.approvals.clear();
        self.error = Some("Codex disconnected.".into());
    }

    pub fn resolve(&mut self, id: &Value, account: &Value) {
        self.approvals
            .retain(|approval| &approval["requestId"] != id || &approval["accountId"] != account);
    }

    pub fn receive(&mut self, event: &Value) {
        let params = &event["params"];
        if params.is_null() {
            return;
        }
        if !event["requestId"].is_null() {
            if !self.approvals.iter().any(|approval| {
                approval["requestId"] == event["requestId"]
                    && approval["accountId"] == event["accountId"]
            }) {
                self.approvals.push(event.clone());
            }
            return;
        }
        match string(&event["method"]) {
            "serverRequest/resolved" => self.resolve(&params["requestId"], &event["accountId"]),
            "error" => {
                self.error =
                    error_message(&params["error"]).or(Some("Codex returned an error.".into()))
            }
            "turn/started" => self.start(&params["turn"]),
            "turn/completed" => {
                let incoming = &params["turn"];
                let Some(id) = incoming["id"].as_str() else {
                    return;
                };
                let active = self.active.as_deref() == Some(id);
                let new_completion = !self
                    .turns
                    .iter()
                    .any(|turn| turn.id() == id && turn.finished.is_some());
                let finishing_start = new_completion && self.active.is_none();
                let queued = if active || finishing_start {
                    self.queued.take()
                } else {
                    None
                };
                let turn = self.turn(id);
                turn.merge(incoming, queued);
                turn.finished = Some(now_ms());
                if active {
                    self.active = None;
                }
                let stopping = matches!(&self.stop, StopState::Requested(turn_id) if turn_id == id)
                    || (self.stop == StopState::WhenStarted && (active || finishing_start));
                if stopping {
                    self.stop = StopState::Idle;
                }
                if stopping || (active && incoming["status"] == "interrupted") {
                    self.queue_paused = !self.follow_ups.is_empty();
                }
                self.approvals.retain(|approval| {
                    approval["params"]["turnId"]
                        .as_str()
                        .map_or(!active, |turn_id| turn_id != id)
                });
                if let Some(error) = error_message(&incoming["error"]) {
                    self.error = Some(error);
                }
            }
            method => {
                let Some(id) = params["turnId"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| self.active.clone())
                else {
                    return;
                };
                match method {
                    "turn/diff/updated" => self.turn(&id).diff = string(&params["diff"]).to_owned(),
                    "turn/plan/updated" => self.turn(&id).plan = values(&params["plan"]).to_vec(),
                    "item/started" | "item/completed" if params["item"].is_object() => {
                        set_item(&mut self.turn(&id).items, &params["item"])
                    }
                    "item/agentMessage/delta"
                    | "item/plan/delta"
                    | "item/commandExecution/outputDelta"
                    | "item/fileChange/patchUpdated" => {
                        let Some(item_id) = params["itemId"].as_str() else {
                            return;
                        };
                        let items = &mut self.turn(&id).items;
                        let index = items
                            .iter()
                            .position(|item| item["id"] == item_id)
                            .unwrap_or_else(|| {
                                let kind = match method {
                                    "item/plan/delta" => "plan",
                                    "item/commandExecution/outputDelta" => "commandExecution",
                                    "item/fileChange/patchUpdated" => "fileChange",
                                    _ => "agentMessage",
                                };
                                items.push(json!({"id": item_id, "type": kind}));
                                items.len() - 1
                            });
                        let item = &mut items[index];
                        if method == "item/fileChange/patchUpdated" {
                            item["changes"] = params["changes"].clone();
                            if item["status"].is_null() {
                                item["status"] = json!("inProgress");
                            }
                            return;
                        }
                        let key = if method == "item/commandExecution/outputDelta" {
                            "aggregatedOutput"
                        } else {
                            "text"
                        };
                        if !item[key].is_string() {
                            item[key] = json!("");
                        }
                        if let Value::String(value) = &mut item[key] {
                            value.push_str(string(&params["delta"]));
                            if key == "aggregatedOutput" && value.len() > 20000 {
                                value.drain(..value.ceil_char_boundary(value.len() - 20000));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_fraction_represents_partial_and_full_usage() {
        let usage = ContextUsage {
            used: 118_000,
            limit: Some(475_000),
        };
        assert_eq!(usage.fraction(), Some(118. / 475.));
        assert_eq!(usage.percentage(), Some(25));
        assert_eq!(ContextUsage { used: 0, ..usage }.fraction(), Some(0.));
        assert_eq!(ContextUsage { used: 500_000, ..usage }.fraction(), Some(1.));
        assert_eq!(ContextUsage { limit: None, ..usage }.fraction(), None);
        assert_eq!(ContextUsage { limit: Some(0), ..usage }.fraction(), None);
    }

    fn complete(thread: &mut Thread, id: &str, status: &str) {
        thread.receive(&json!({
            "method": "turn/completed",
            "params": {"turn": {"id": id, "status": status}},
        }));
    }

    fn enqueue(thread: &mut Thread, text: &str) {
        thread.follow_ups.push_back(Message {
            id: Uuid::new_v4(),
            text: text.into(),
            attachments: Vec::new(),
            skills: Vec::new(),
            plan: None,
        });
    }

    #[test]
    fn stop_preserves_fifo_queue_even_when_the_turn_finishes_before_the_interrupt() {
        let mut thread = Thread::default();
        thread.start(&json!({"id": "turn-1", "status": "inProgress"}));
        thread.stop = StopState::Requested("turn-1".into());
        enqueue(&mut thread, "first");
        enqueue(&mut thread, "second");
        complete(&mut thread, "turn-1", "completed");
        assert!(thread.active.is_none());
        assert!(thread.stop == StopState::Idle);
        assert!(thread.queue_paused);
        assert_eq!(thread.follow_ups.pop_front().unwrap().text, "first");
        assert_eq!(thread.follow_ups.pop_front().unwrap().text, "second");
    }

    #[test]
    fn duplicate_completion_leaves_a_pending_stop_for_the_next_turn_in_place() {
        let mut thread = Thread::default();
        complete(&mut thread, "turn-1", "completed");
        thread.queued = Some(json!({"id": "pending-message"}));
        thread.stop = StopState::WhenStarted;
        enqueue(&mut thread, "follow-up");
        complete(&mut thread, "turn-1", "completed");
        assert!(thread.stop == StopState::WhenStarted);
        assert!(!thread.queue_paused);
        assert!(thread.queued.is_some());
        complete(&mut thread, "turn-2", "interrupted");
        assert!(thread.stop == StopState::Idle);
        assert!(thread.queue_paused);
        assert_eq!(thread.turns[1].items[0]["id"], "pending-message");
    }

    #[test]
    fn normal_completion_leaves_the_queue_ready_to_dispatch() {
        let mut thread = Thread::default();
        thread.start(&json!({"id": "turn-1", "status": "inProgress"}));
        enqueue(&mut thread, "follow-up");
        complete(&mut thread, "turn-1", "completed");
        assert!(thread.active.is_none());
        assert!(!thread.queue_paused);
        assert_eq!(thread.follow_ups.pop_front().unwrap().text, "follow-up");
    }

    #[test]
    fn moves_and_removes_queued_messages_by_id() {
        let mut thread = Thread::default();
        enqueue(&mut thread, "first");
        enqueue(&mut thread, "second");
        enqueue(&mut thread, "third");
        let first = thread.follow_ups[0].id;
        let second = thread.follow_ups[1].id;
        let third = thread.follow_ups[2].id;
        thread.queue_paused = true;
        thread.move_follow_up(third, -1);
        assert_eq!(thread.follow_ups[1].id, third);
        thread.sending_follow_up = Some(third);
        thread.move_follow_up(first, 1);
        assert_eq!(thread.follow_ups[0].id, first);
        thread.remove_follow_up(second);
        thread.remove_follow_up(third);
        assert!(thread.queue_paused);
        thread.remove_follow_up(first);
        assert!(thread.follow_ups.is_empty());
        assert!(!thread.queue_paused);
    }
}
