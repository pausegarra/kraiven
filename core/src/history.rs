use crate::store::{message, FileLock, Result};
use std::collections::HashSet;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::{symlink, DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const SESSION_DIRS: [&str; 2] = ["sessions", "archived_sessions"];
const PENDING: &str = ".kraiven-index-pending";
const WRITERS: &str = "thread-writer-locks";
const COORDINATION: &str = ".coordination.lock";
const TURNS: &str = ".kraiven-usage-turns";

// Only the private history predating the switch and turns started by Kraiven
// belong to our usage report. Other clients can resume the same thread.
pub fn record_turn(profile: &Path, id: &str) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(profile.join(TURNS))
        .map_err(message)?;
    file.write_all(format!("{id}\n").as_bytes())
        .map_err(message)
}

pub fn turns(profile: &Path) -> Result<HashSet<String>> {
    match fs::read_to_string(profile.join(TURNS)) {
        Ok(ids) => Ok(ids
            .lines()
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(HashSet::new()),
        Err(e) => Err(message(e)),
    }
}

fn remember_private_turns(profile: &Path, files: &[PathBuf]) -> Result<()> {
    let mut known = turns(profile)?;
    for path in files
        .iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
    {
        let reader = BufReader::new(fs::File::open(path).map_err(message)?);
        for line in reader.lines() {
            let line = line.map_err(message)?;
            if !line.contains("\"turn_id\"") {
                continue;
            }
            let Ok(event) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            let payload = &event["payload"];
            if event["type"] == "turn_context"
                || event["type"] == "token_usage_record"
                || (event["type"] == "event_msg"
                    && matches!(
                        payload["type"].as_str(),
                        Some("task_started" | "turn_started")
                    ))
            {
                if let Some(id) = payload["turn_id"].as_str() {
                    if known.insert(id.to_owned()) {
                        record_turn(profile, id)?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn directory(path: &Path) -> Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => Ok(()),
        Err(e)
            if e.kind() == io::ErrorKind::AlreadyExists
                && path.symlink_metadata().is_ok_and(|m| m.is_dir()) =>
        {
            Ok(())
        }
        Err(e) => Err(format!("Cannot prepare {}: {e}", path.display())),
    }
}

// Reverting a conversation adds a second UUID after the original thread ID.
fn rollout_id(path: &Path) -> Option<Uuid> {
    let name = path.file_name()?.to_str()?.strip_prefix("rollout-")?;
    let stem = name
        .strip_suffix(".zst")
        .unwrap_or(name)
        .strip_suffix(".jsonl")?;
    let thread = stem.split('_').next()?;
    Uuid::parse_str(thread.get(thread.len().checked_sub(36)?..)?).ok()
}

fn collect_files(root: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(root).map_err(message)? {
        let entry = entry.map_err(message)?;
        let kind = entry.file_type().map_err(message)?;
        if kind.is_dir() {
            collect_files(&entry.path(), files)?;
        } else if kind.is_file() {
            files.push(entry.path());
        } else {
            return Err(format!(
                "Unexpected entry in Codex history: {}",
                entry.path().display()
            ));
        }
    }
    Ok(())
}

fn same_file(a: &Path, b: &Path) -> Result<bool> {
    let left = a.symlink_metadata().map_err(message)?;
    let right = b.symlink_metadata().map_err(message)?;
    Ok(left.is_file() && right.is_file() && left.dev() == right.dev() && left.ino() == right.ino())
}

fn coordinate(folder: &Path) -> Result<FileLock> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW)
        .open(folder.join(COORDINATION))
        .map_err(message)?;
    file.try_lock().map_err(|e| {
        format!(
            "Cannot coordinate Codex history at {}: {e}",
            folder.display()
        )
    })?;
    Ok(FileLock(file))
}

// Link before unlinking so a retry can recognize partially migrated files by inode.
// Open writers and advisory locks continue to refer to the same file.
fn link_contents(source: &Path, target: &Path) -> Result<()> {
    for entry in fs::read_dir(source).map_err(message)? {
        let entry = entry.map_err(message)?;
        // Each store keeps its own coordination lock. Per-thread locks move
        // with their open file descriptions into the shared directory.
        if source.ends_with(WRITERS) && entry.file_name() == COORDINATION {
            continue;
        }
        let from = entry.path();
        let to = target.join(entry.file_name());
        let kind = entry.file_type().map_err(message)?;
        if kind.is_dir() {
            directory(&to)?;
            link_contents(&from, &to)?;
        } else if kind.is_file() {
            if let Err(e) = fs::hard_link(&from, &to) {
                if e.kind() != io::ErrorKind::AlreadyExists || !same_file(&from, &to)? {
                    return Err(format!(
                        "Cannot merge {} into {}: {e}",
                        from.display(),
                        to.display()
                    ));
                }
            }
        } else {
            return Err(format!(
                "Unexpected entry in Codex history: {}",
                from.display()
            ));
        }
    }
    Ok(())
}

pub fn prepare(profile: &Path, shared: &Path) -> Result<()> {
    directory(shared)?;
    let mut private = Vec::new();
    // The writer locks must be shared before exposing any session to other apps.
    for name in [
        WRITERS,
        "rollout-migrations",
        "sessions",
        "archived_sessions",
    ] {
        let target = shared.join(name);
        let source = profile.join(name);
        directory(&target)?;
        match source.symlink_metadata() {
            Ok(meta) if meta.is_symlink() && fs::read_link(&source).map_err(message)? == target => {
                continue
            }
            Ok(meta) if meta.is_dir() => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            _ => {
                return Err(format!(
                    "Unexpected Codex history location: {}",
                    source.display()
                ))
            }
        }
        private.push((source, target));
    }
    if private.is_empty() {
        return Ok(());
    }
    let local_locks = profile.join(WRITERS);
    let _local_guard = if local_locks.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        Some(coordinate(&local_locks)?)
    } else {
        None
    };
    let _shared_guard = coordinate(&shared.join(WRITERS))?;
    let mut files = Vec::new();
    for (source, _) in &private {
        if SESSION_DIRS.iter().any(|name| source.ends_with(name))
            && source.try_exists().map_err(message)?
        {
            collect_files(source, &mut files)?;
        }
    }
    let incoming: HashSet<_> = files.iter().filter_map(|path| rollout_id(path)).collect();
    if !incoming.is_empty() {
        let mut existing = Vec::new();
        for name in SESSION_DIRS {
            collect_files(&shared.join(name), &mut existing)?;
        }
        for path in existing {
            if rollout_id(&path).is_some_and(|id| incoming.contains(&id)) {
                let original = profile.join(path.strip_prefix(shared).unwrap());
                if !same_file(&original, &path).unwrap_or(false) {
                    return Err(format!(
                        "Conflicting Codex history at {}. Both copies were kept.",
                        path.display()
                    ));
                }
            }
        }
        let pending = profile.join(PENDING);
        directory(&pending)?;
        for id in incoming {
            fs::write(pending.join(id.to_string()), []).map_err(message)?;
        }
    }
    if !files.is_empty() {
        remember_private_turns(profile, &files)?;
    }
    for (source, target) in private {
        if source.try_exists().map_err(message)? {
            link_contents(&source, &target)?;
            // Keep the original links outside the active history as a rollback
            // point. A crash before symlink creation leaves all data accessible.
            let previous = profile.join(format!(
                ".kraiven-previous-{}",
                source.file_name().unwrap().to_string_lossy()
            ));
            if previous.try_exists().map_err(message)? {
                return Err(format!(
                    "Previous migration found at {}",
                    previous.display()
                ));
            }
            fs::rename(&source, &previous).map_err(message)?;
            if let Err(error) = symlink(&target, &source) {
                if source
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
                {
                    fs::rename(previous, &source).map_err(message)?;
                }
                return Err(message(error));
            }
        } else {
            symlink(&target, &source).map_err(message)?;
        }
    }
    Ok(())
}

pub fn index_pending(profile: &Path, mut read: impl FnMut(&str) -> bool) {
    let Ok(entries) = fs::read_dir(profile.join(PENDING)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(id) = name.to_str() else { continue };
        if Uuid::parse_str(id).is_ok() && read(id) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_history_and_writer_locks_without_replacing_open_files() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("profile");
        let shared = root.path().join("shared");
        fs::create_dir_all(profile.join("sessions/2026")).unwrap();
        fs::create_dir_all(profile.join("thread-writer-locks")).unwrap();
        let id = Uuid::new_v4();
        let session = format!(
            "sessions/2026/rollout-2026-12-22T12-00-00-{id}_{}.jsonl",
            Uuid::new_v4()
        );
        let lock = format!("thread-writer-locks/{id}.lock");
        let mut writer = fs::File::create(profile.join(&session)).unwrap();
        let held = fs::File::create(profile.join(&lock)).unwrap();
        held.lock().unwrap();
        fs::write(profile.join("auth.json"), "{}").unwrap();
        fs::create_dir_all(shared.join(WRITERS)).unwrap();
        let other_writer = coordinate(&shared.join(WRITERS)).unwrap();
        assert!(prepare(&profile, &shared).is_err());
        drop(other_writer);
        prepare(&profile, &shared).unwrap();
        prepare(&profile, &shared).unwrap();
        writeln!(writer, "test").unwrap();
        assert_eq!(fs::read_to_string(shared.join(&session)).unwrap(), "test\n");
        assert!(fs::File::open(shared.join(lock))
            .unwrap()
            .try_lock()
            .is_err());
        assert!(!shared.join("auth.json").exists());
        assert!(profile.join("archived_sessions").is_symlink());
        let pending = profile.join(PENDING).join(id.to_string());
        index_pending(&profile, |_| false);
        assert!(pending.exists());
        index_pending(&profile, |thread| thread == id.to_string());
        assert!(!pending.exists());
    }

    #[test]
    fn refuses_divergent_session_even_when_the_other_copy_is_archived() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("profile");
        let shared = root.path().join("shared");
        fs::create_dir_all(profile.join("sessions")).unwrap();
        fs::create_dir_all(shared.join("archived_sessions")).unwrap();
        let name = format!("rollout-2026-12-22T12-00-00-{}.jsonl", Uuid::new_v4());
        let local = profile.join("sessions").join(&name);
        let other = shared.join("archived_sessions").join(&name);
        fs::write(&local, "local").unwrap();
        fs::write(&other, "other").unwrap();
        assert!(prepare(&profile, &shared).is_err());
        assert_eq!(fs::read_to_string(local).unwrap(), "local");
        assert_eq!(fs::read_to_string(other).unwrap(), "other");
        assert!(!shared.join("sessions").join(name).exists());
    }
}
