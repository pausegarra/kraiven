use crate::{
    files,
    store::{message, Result},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

type Snapshot = BTreeMap<String, Entry>;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
enum Entry {
    File { hash: String, mode: u32 },
    Link { target: PathBuf },
}

#[derive(Deserialize, Serialize)]
struct Checkpoint {
    root: PathBuf,
    before: Snapshot,
    after: Snapshot,
}

impl Checkpoint {
    fn compact(&mut self) -> bool {
        let before = &mut self.before;
        let count = before.len();
        self.after.retain(|path, entry| {
            if before.get(path) == Some(entry) {
                before.remove(path);
                false
            } else {
                true
            }
        });
        before.len() != count
    }

    fn save(&self, path: &Path) -> Result<()> {
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir).map_err(message)?;
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(message)?;
        serde_json::to_writer(&mut file, self).map_err(message)?;
        file.as_file().sync_all().map_err(message)?;
        file.persist(path).map_err(message)?;
        Ok(())
    }
}

fn file_hashes(snapshot: &Snapshot) -> impl Iterator<Item = &String> {
    snapshot.values().filter_map(|entry| match entry {
        Entry::File { hash, .. } => Some(hash),
        Entry::Link { .. } => None,
    })
}

fn staging(storage: &Path) -> Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix("pending-")
        .tempdir_in(storage)
        .map_err(message)
}

pub struct Capture {
    storage: PathBuf,
    pending: tempfile::TempDir,
    root: PathBuf,
    before: Snapshot,
}

impl Capture {
    pub fn start(storage: PathBuf, root: &Path) -> Result<Self> {
        let pending = staging(&storage)?;
        let before = snapshot(&storage, root, &Snapshot::new(), Some(pending.path()))?;
        Ok(Self {
            storage,
            pending,
            root: root.into(),
            before,
        })
    }

    pub fn finish(self, chat: &str, turn: &str) -> Result<()> {
        let path = checkpoint_path(&self.storage, chat, turn)?;
        let after = snapshot(&self.storage, &self.root, &self.before, None)?;
        let mut checkpoint = Checkpoint {
            root: self.root,
            before: self.before,
            after,
        };
        checkpoint.compact();
        // Only preimages are needed to rewind. The after hashes guard against
        // external edits. Rollback copies are made on demand in prepare().
        let blobs = self.storage.join("blobs");
        fs::create_dir_all(&blobs).map_err(message)?;
        for hash in file_hashes(&checkpoint.before) {
            match fs::hard_link(self.pending.path().join(hash), blobs.join(hash)) {
                Ok(()) => (),
                Err(error)
                    if error.kind() == ErrorKind::AlreadyExists && blobs.join(hash).is_file() =>
                {
                    ()
                }
                Err(error) => return Err(message(error)),
            }
        }
        checkpoint.save(&path)
    }
}

pub(crate) fn discard(storage: &Path, chat: &str, turns: &[String]) -> Result<()> {
    for turn in turns {
        fs::remove_file(checkpoint_path(storage, chat, turn)?).map_err(message)?;
    }
    Ok(())
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
}

// Collect names before rewriting or unlinking entries in the directory.
fn children(dir: &Path) -> Result<Vec<fs::DirEntry>> {
    match metadata(dir)? {
        None => return Ok(Vec::new()),
        Some(info) if !info.is_dir() => {
            return Err(format!("Invalid directory: {}", dir.display()))
        }
        _ => {}
    }
    fs::read_dir(dir)
        .map_err(message)?
        .collect::<io::Result<Vec<_>>>()
        .map_err(message)
}

// Called under the workspace lock before any turns start. Never sweep if
// even one checkpoint could not be read. Blobs may be shared across chats.
pub(crate) fn maintain(storage: &Path) -> Result<()> {
    for item in children(storage)? {
        if item.file_name().to_string_lossy().starts_with("pending-")
            && item.file_type().map_err(message)?.is_dir()
        {
            fs::remove_dir_all(item.path()).map_err(message)?;
        }
    }

    let mut live = BTreeSet::new();
    for chat in children(&storage.join("chats"))? {
        if chat.file_name() == ".DS_Store" {
            continue;
        }
        for item in children(&chat.path())? {
            // Hidden files (including interrupted atomic writes) cannot be turn IDs.
            if item.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if !item.file_type().map_err(message)?.is_file() {
                return Err("Invalid checkpoint.".into());
            }
            let mut checkpoint: Checkpoint =
                serde_json::from_slice(&fs::read(item.path()).map_err(message)?)
                    .map_err(message)?;
            if checkpoint.compact() {
                checkpoint.save(&item.path())?;
            }
            live.extend(file_hashes(&checkpoint.before).cloned());
        }
    }
    for item in children(&storage.join("blobs"))? {
        if item.file_type().map_err(message)?.is_file()
            && item
                .file_name()
                .to_str()
                .is_some_and(|hash| valid_hash(hash) && !live.contains(hash))
        {
            fs::remove_file(item.path()).map_err(message)?;
        }
    }
    Ok(())
}

fn checkpoint_path(storage: &Path, chat: &str, turn: &str) -> Result<PathBuf> {
    for id in [chat, turn] {
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("Invalid chat or turn identifier.".into());
        }
    }
    Ok(storage.join("chats").join(chat).join(turn))
}

pub fn available(storage: &Path, chat: &str, turn: &str) -> bool {
    checkpoint_path(storage, chat, turn).is_ok_and(|path| path.is_file())
}

fn relative(path: &str) -> Result<&Path> {
    let path = Path::new(path);
    if path.as_os_str().is_empty()
        || path.components().any(
            |part| !matches!(part, Component::Normal(name) if !name.eq_ignore_ascii_case(".git")),
        )
    {
        return Err("Invalid checkpoint path.".into());
    }
    Ok(path)
}

fn paths(root: &Path, directory: &Path, entries: &mut BTreeSet<String>) -> Result<()> {
    for child in fs::read_dir(directory).map_err(message)? {
        let child = child.map_err(message)?;
        if child.file_name().eq_ignore_ascii_case(".git") {
            continue;
        }
        let path = child.path();
        if child.file_type().map_err(message)?.is_dir() {
            paths(root, &path, entries)?;
        } else {
            entries.insert(
                path.strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .ok_or("Checkpoint paths must be UTF-8.")?
                    .into(),
            );
        }
    }
    Ok(())
}

fn snapshot(
    storage: &Path,
    root: &Path,
    before: &Snapshot,
    pending: Option<&Path>,
) -> Result<Snapshot> {
    files::root(root)?;
    if storage.starts_with(root) {
        return Err("The workspace contains Kraiven’s checkpoint storage.".into());
    }
    let repository = files::git(root, &["rev-parse", "--is-inside-work-tree"])?;
    let mut entries = BTreeSet::new();
    if repository.status.success() && repository.stdout == b"true\n" {
        let listed = files::git(
            root,
            &[
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ],
        )?;
        if !listed.status.success() {
            return Err(message(String::from_utf8_lossy(&listed.stderr)));
        }
        for path in listed
            .stdout
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
        {
            entries.insert(std::str::from_utf8(path).map_err(message)?.to_owned());
        }
    } else {
        paths(root, root, &mut entries)?;
    }
    entries.extend(before.keys().cloned());
    let mut captured = Snapshot::new();
    for path in entries {
        let rel = relative(&path)?;
        if let Some(entry) = read_entry(root, rel, ReadMode::Snapshot(pending))? {
            captured.insert(path, entry);
        }
    }
    Ok(captured)
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

// Clone from an open descriptor on APFS so unchanged data shares disk
// blocks even while a turn is running. Other volumes use a private copy.
fn stage(input: &mut fs::File, destination: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::{fd::AsRawFd, unix::ffi::OsStrExt};
        let path = std::ffi::CString::new(destination.as_os_str().as_bytes()).map_err(message)?;
        // SAFETY: input and the NUL-terminated destination outlive this call.
        if unsafe { libc::fclonefileat(input.as_raw_fd(), libc::AT_FDCWD, path.as_ptr(), 0) } == 0 {
            return Ok(());
        }
    }
    let mut output = fs::File::create_new(destination).map_err(message)?;
    io::copy(input, &mut output).map_err(message)?;
    Ok(())
}

enum ReadMode<'a> {
    Snapshot(Option<&'a Path>),
    Check,
}

// Inspect each ancestor so a symlink is captured as a link and never traversed.
fn read_entry(root: &Path, path: &Path, read: ReadMode<'_>) -> Result<Option<Entry>> {
    let mut target = root.to_owned();
    let mut parts = path.components().peekable();
    while let Some(part) = parts.next() {
        target.push(part);
        let Some(info) = metadata(&target)? else {
            return Ok(None);
        };
        if parts.peek().is_some() {
            if !info.is_dir() {
                if matches!(read, ReadMode::Snapshot(_)) {
                    return Ok(None);
                }
                return Err(format!("Cannot rewind through {}.", target.display()));
            }
        } else if info.is_symlink() {
            return Ok(Some(Entry::Link {
                target: fs::read_link(&target).map_err(message)?,
            }));
        } else if info.is_file() {
            let mut input = fs::File::open(&target).map_err(message)?;
            let staged = if let ReadMode::Snapshot(Some(dir)) = read {
                let copy = dir.join(uuid::Uuid::new_v4().to_string());
                stage(&mut input, &copy)?;
                input = fs::File::open(&copy).map_err(message)?;
                Some((dir, copy))
            } else {
                None
            };
            let mut hash = Sha256::new();
            io::copy(&mut input, &mut hash).map_err(message)?;
            let hash = format!("{:x}", hash.finalize());
            if let Some((dir, copy)) = staged {
                fs::rename(copy, dir.join(&hash)).map_err(message)?;
            }
            return Ok(Some(Entry::File {
                hash,
                mode: mode(&info),
            }));
        } else if info.is_dir() && matches!(read, ReadMode::Snapshot(_)) {
            // A Git submodule or nested checkout is listed as a directory by Git.
            return Ok(None);
        } else {
            return Err(format!(
                "Cannot rewind {} because its file type changed.",
                target.display()
            ));
        }
    }
    Ok(None)
}

#[cfg(unix)]
fn mode(info: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    info.permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn mode(info: &fs::Metadata) -> u32 {
    u32::from(info.permissions().readonly())
}

fn install(root: &Path, path: &Path, blobs: &Path, entry: Option<&Entry>) -> Result<()> {
    let target = root.join(path);
    let Some(entry) = entry else {
        return fs::remove_file(target).map_err(message);
    };
    let parent = target.parent().unwrap();
    fs::create_dir_all(parent).map_err(message)?;
    match entry {
        Entry::File { hash, mode } => {
            let mut file = tempfile::NamedTempFile::new_in(parent).map_err(message)?;
            let mut input = fs::File::open(blobs.join(hash)).map_err(message)?;
            io::copy(&mut input, &mut file).map_err(message)?;
            #[cfg(unix)]
            let permissions = {
                use std::os::unix::fs::PermissionsExt;
                fs::Permissions::from_mode(*mode)
            };
            #[cfg(not(unix))]
            let permissions = {
                let mut permissions = file.as_file().metadata().map_err(message)?.permissions();
                permissions.set_readonly(*mode != 0);
                permissions
            };
            file.as_file()
                .set_permissions(permissions)
                .map_err(message)?;
            file.persist(target).map_err(message)?;
        }
        Entry::Link { target: link } => {
            #[cfg(unix)]
            {
                let temp = tempfile::tempdir_in(parent).map_err(message)?;
                let item = temp.path().join("link");
                std::os::unix::fs::symlink(link, &item).map_err(message)?;
                fs::rename(item, target).map_err(message)?;
            }
            #[cfg(not(unix))]
            return Err(format!("Cannot restore symbolic link {}.", link.display()));
        }
    }
    Ok(())
}

struct Change {
    original: Option<Entry>,
    desired: Option<Entry>,
}

pub struct Rewind {
    root: PathBuf,
    blobs: PathBuf,
    rollback: tempfile::TempDir,
    changes: BTreeMap<String, Change>,
}

impl Rewind {
    pub fn prepare(storage: &Path, root: &Path, chat: &str, turns: &[String]) -> Result<Self> {
        files::root(root)?;
        let mut changes = BTreeMap::<String, Change>::new();
        for turn in turns.iter().rev() {
            let file = fs::File::open(checkpoint_path(storage, chat, turn)?)
                .map_err(|_| "A turn in this range has no file checkpoint.")?;
            let saved: Checkpoint =
                serde_json::from_reader(io::BufReader::new(file)).map_err(message)?;
            if saved.root != root {
                return Err("The workspace folder changed since this checkpoint.".into());
            }
            for path in saved.before.keys().chain(
                saved
                    .after
                    .keys()
                    .filter(|path| !saved.before.contains_key(*path)),
            ) {
                let before = saved.before.get(path);
                let after = saved.after.get(path);
                if before == after {
                    continue;
                }
                let rel = relative(path)?;
                let change = match changes.entry(path.clone()) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let current = read_entry(root, rel, ReadMode::Check)?;
                        entry.insert(Change {
                            original: current.clone(),
                            desired: current,
                        })
                    }
                };
                if change.desired.as_ref() != after {
                    return Err(format!(
                        "“{path}” changed outside the selected turns. Rewind was cancelled."
                    ));
                }
                change.desired = before.cloned();
            }
        }
        changes.retain(|_, change| change.desired != change.original);
        let blobs = storage.join("blobs");
        let rollback = staging(storage)?;
        for (path, change) in &changes {
            if let Some(Entry::File { hash, .. }) = &change.desired {
                if !valid_hash(hash) || !blobs.join(hash).is_file() {
                    return Err("A file is missing from the checkpoint.".into());
                }
            }
            if let Some(Entry::File { hash, .. }) = &change.original {
                if !rollback.path().join(hash).is_file()
                    && read_entry(
                        root,
                        relative(path)?,
                        ReadMode::Snapshot(Some(rollback.path())),
                    )? != change.original
                {
                    return Err(format!("“{path}” changed during rewind."));
                }
            }
        }
        Ok(Self {
            root: root.into(),
            blobs,
            rollback,
            changes,
        })
    }

    pub fn apply(&self) -> Result<()> {
        let mut applied = Vec::new();
        for (path, change) in &self.changes {
            if let Err(error) = self.replace(
                path,
                change.original.as_ref(),
                change.desired.as_ref(),
                &self.blobs,
            ) {
                return Err(match self.restore(applied.into_iter().rev()) {
                    Ok(()) => error,
                    Err(restore) => format!("{error} Could not restore all files: {restore}"),
                });
            }
            applied.push((path, change));
        }
        Ok(())
    }

    pub fn undo(&self) -> Result<()> {
        self.restore(self.changes.iter().rev())
    }

    fn restore<'a>(&self, changes: impl Iterator<Item = (&'a String, &'a Change)>) -> Result<()> {
        let errors: Vec<_> = changes
            .filter_map(|(path, change)| {
                self.replace(
                    path,
                    change.desired.as_ref(),
                    change.original.as_ref(),
                    self.rollback.path(),
                )
                .err()
            })
            .collect();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
    }

    fn replace(
        &self,
        path: &str,
        expected: Option<&Entry>,
        value: Option<&Entry>,
        blobs: &Path,
    ) -> Result<()> {
        files::root(&self.root)?;
        let rel = relative(path)?;
        if read_entry(&self.root, rel, ReadMode::Check)?.as_ref() != expected {
            return Err(format!("“{path}” changed during rewind."));
        }
        install(&self.root, rel, blobs, value).map_err(|error| format!("“{path}”: {error}"))
    }

    pub fn paths(&self) -> impl Iterator<Item = &String> {
        self.changes.keys()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_keeps_changed_preimages_and_drops_cancelled_captures() -> Result<()> {
        let workspace = tempfile::tempdir().map_err(message)?;
        let root = workspace.path().canonicalize().map_err(message)?;
        let storage = tempfile::tempdir().map_err(message)?;
        let dir = storage.path();
        let blobs = dir.join("blobs");
        fs::write(root.join("large"), vec![7; 1024 * 1024]).map_err(message)?;
        drop(Capture::start(dir.into(), &root)?);
        assert!(children(dir)?.is_empty());
        Capture::start(dir.into(), &root)?.finish("chat", "empty")?;
        assert!(available(dir, "chat", "empty"));
        assert!(children(&blobs)?.is_empty());
        let file = root.join("edited");
        fs::write(&file, "old").map_err(message)?;
        let capture = Capture::start(dir.into(), &root)?;
        fs::write(&file, "new").map_err(message)?;
        fs::write(root.join("added"), "added").map_err(message)?;
        capture.finish("chat", "edit")?;
        let saved = children(&blobs)?;
        assert_eq!(saved.len(), 1);
        assert_eq!(fs::read(saved[0].path()).map_err(message)?, b"old");
        let checkpoint: Checkpoint = serde_json::from_slice(
            &fs::read(checkpoint_path(dir, "chat", "edit")?).map_err(message)?,
        )
        .map_err(message)?;
        assert_eq!(checkpoint.before.len(), 1);
        assert_eq!(checkpoint.after.len(), 2);
        Ok(())
    }

    #[test]
    fn compacts_legacy_checkpoints_and_preserves_shared_history() -> Result<()> {
        let workspace = tempfile::tempdir().map_err(message)?;
        let root = workspace.path().canonicalize().map_err(message)?;
        let storage = tempfile::tempdir().map_err(message)?;
        let dir = storage.path();
        let blobs = dir.join("blobs");
        fs::create_dir(&blobs).map_err(message)?;
        let file = root.join("edited");
        fs::write(root.join("untouched"), "unchanged").map_err(message)?;
        fs::write(&file, "original").map_err(message)?;
        let before = snapshot(dir, &root, &Snapshot::new(), Some(&blobs))?;
        fs::write(&file, "result").map_err(message)?;
        let after = snapshot(dir, &root, &before, Some(&blobs))?;
        let legacy = Checkpoint {
            root: root.clone(),
            before,
            after,
        };
        for chat in ["one", "two"] {
            legacy.save(&checkpoint_path(dir, chat, "turn")?)?;
        }
        let invalid = checkpoint_path(dir, "one", "invalid")?;
        fs::write(&invalid, "{").map_err(message)?;
        assert!(maintain(dir).is_err());
        assert_eq!(children(&blobs)?.len(), 3);
        fs::remove_file(invalid).map_err(message)?;
        maintain(dir)?;
        assert_eq!(children(&blobs)?.len(), 1);
        let turns = ["turn".into()];
        discard(dir, "one", &turns)?;
        maintain(dir)?;
        let rewind = Rewind::prepare(dir, &root, "two", &turns)?;
        rewind.apply()?;
        assert_eq!(fs::read(&file).map_err(message)?, b"original");
        rewind.undo()?;
        assert_eq!(fs::read(&file).map_err(message)?, b"result");
        drop(rewind);
        discard(dir, "two", &turns)?;
        maintain(dir)?;
        assert!(children(&blobs)?.is_empty());
        Ok(())
    }

    #[test]
    fn restores_multiple_turns_without_overwriting_other_work() -> Result<()> {
        let workspace = tempfile::tempdir().map_err(message)?;
        let root = workspace.path().canonicalize().map_err(message)?;
        let storage = tempfile::tempdir().map_err(message)?;
        let existing = root.join("existing");
        let removed = root.join("removed");
        let added = root.join("nested/added");
        let other = root.join("other");
        fs::write(&existing, b"local edits").map_err(message)?;
        fs::write(&removed, [0, 255]).map_err(message)?;
        let before = Capture::start(storage.path().into(), &root)?;
        fs::write(&existing, b"first turn").map_err(message)?;
        fs::remove_file(&removed).map_err(message)?;
        before.finish("chat", "first")?;

        fs::write(&other, b"between turns").map_err(message)?;
        let before = Capture::start(storage.path().into(), &root)?;
        fs::write(&existing, b"second turn").map_err(message)?;
        fs::create_dir(added.parent().unwrap()).map_err(message)?;
        fs::write(&added, [1, 0, 2]).map_err(message)?;
        before.finish("chat", "second")?;
        fs::write(&other, b"after turns").map_err(message)?;

        let turns = ["first".into(), "second".into()];
        let rewind = Rewind::prepare(storage.path(), &root, "chat", &turns)?;
        rewind.apply()?;
        assert_eq!(fs::read(&existing).map_err(message)?, b"local edits");
        assert_eq!(fs::read(&removed).map_err(message)?, [0, 255]);
        assert!(!added.exists());
        assert_eq!(fs::read(&other).map_err(message)?, b"after turns");

        rewind.undo()?;
        assert_eq!(fs::read(&existing).map_err(message)?, b"second turn");
        assert!(!removed.exists());
        assert_eq!(fs::read(&added).map_err(message)?, [1, 0, 2]);

        fs::write(&existing, b"new edit").map_err(message)?;
        assert!(Rewind::prepare(storage.path(), &root, "chat", &turns).is_err());
        assert_eq!(fs::read(&existing).map_err(message)?, b"new edit");
        assert!(added.exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn skips_ignored_files_and_restores_symlinks_without_following_them() -> Result<()> {
        let workspace = tempfile::tempdir().map_err(message)?;
        let root = workspace.path().canonicalize().map_err(message)?;
        let storage = tempfile::tempdir().map_err(message)?;
        assert!(files::git(&root, &["init", "-q"])?.status.success());
        fs::write(root.join(".gitignore"), "ignored\n").map_err(message)?;
        let ignored = root.join("ignored");
        let link = root.join("link");
        fs::write(&ignored, "original").map_err(message)?;
        std::os::unix::fs::symlink("ignored", &link).map_err(message)?;
        let before = Capture::start(storage.path().into(), &root)?;
        fs::remove_file(&link).map_err(message)?;
        fs::write(&link, "replacement").map_err(message)?;
        fs::write(&ignored, "still here").map_err(message)?;
        before.finish("chat", "turn")?;
        let rewind = Rewind::prepare(storage.path(), &root, "chat", &["turn".into()])?;
        rewind.apply()?;
        assert_eq!(fs::read_link(link).map_err(message)?, Path::new("ignored"));
        assert_eq!(fs::read_to_string(ignored).map_err(message)?, "still here");
        Ok(())
    }
}
