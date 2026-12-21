use crate::store::{message, Result};
use serde::Serialize;
use std::collections::{BinaryHeap, VecDeque};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const MAX_FILE: u64 = 2 * 1024 * 1024;
const FILE_SUGGESTIONS: usize = 20;

#[derive(Clone, Serialize)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub directory: bool,
}

#[derive(Clone, Serialize)]
pub struct Change {
    pub path: String,
    pub staged: char,
    pub unstaged: char,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Changes {
    pub git: bool,
    pub branch: Option<String>,
    pub files: Vec<Change>,
}

#[derive(Clone, Serialize)]
pub struct Diff {
    pub staged: String,
    pub unstaged: String,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ReadFile {
    Text { content: String },
    Unsupported { message: &'static str },
}

pub fn root(directory: &Path) -> Result<PathBuf> {
    let resolved = directory.canonicalize().map_err(message)?;
    if !resolved.is_dir() || resolved != directory {
        return Err("The workspace folder has moved.".into());
    }
    Ok(resolved)
}

fn relative(path: &str, allow_empty: bool) -> Result<&Path> {
    let path = Path::new(path);
    if (!allow_empty && path.as_os_str().is_empty())
        || path.components().any(
            |part| !matches!(part, Component::Normal(name) if !name.eq_ignore_ascii_case(".git")),
        )
    {
        return Err("This path is outside the workspace or reserved for Git.".into());
    }
    Ok(path)
}

pub(crate) fn resolve(directory: &Path, path: &str, allow_empty: bool) -> Result<PathBuf> {
    let mut resolved = root(directory)?;
    for part in relative(path, allow_empty)?.components() {
        resolved.push(part.as_os_str());
        if resolved.symlink_metadata().map_err(message)?.is_symlink() {
            return Err("Open the target folder to access symbolic links.".into());
        }
    }
    Ok(resolved)
}

pub fn list(directory: &Path, path: &str) -> Result<Vec<Entry>> {
    let base = root(directory)?;
    let dir = resolve(directory, path, true)?;
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).map_err(message)? {
        let entry = entry.map_err(message)?;
        let kind = entry.file_type().map_err(message)?;
        if entry.file_name().eq_ignore_ascii_case(".git") || (!kind.is_file() && !kind.is_dir()) {
            continue;
        }
        let name = entry.file_name();
        let absolute = entry.path();
        let (Some(name), Some(path)) = (
            name.to_str(),
            absolute.strip_prefix(&base).ok().and_then(Path::to_str),
        ) else {
            continue;
        };
        entries.push(Entry {
            name: name.into(),
            path: path.into(),
            directory: kind.is_dir(),
        });
    }
    entries.sort_by(|a, b| {
        b.directory
            .cmp(&a.directory)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

pub fn search(directory: &Path, query: &str, cancelled: impl Fn() -> bool) -> Result<Vec<String>> {
    let base = root(directory)?;
    let query = query.strip_prefix("./").unwrap_or(query).to_lowercase();
    let mut directories = VecDeque::from([(base.clone(), 0)]);
    let mut matches = BinaryHeap::new();
    while let Some((directory, depth)) = directories.pop_front() {
        if cancelled() {
            return Ok(Vec::new());
        }
        if query.is_empty()
            && matches.peek().is_some_and(|(_, last_depth, _, _)| {
                matches.len() == FILE_SUGGESTIONS && *last_depth < depth
            })
        {
            break;
        }
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if depth == 0 => return Err(message(error)),
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            if cancelled() {
                return Ok(Vec::new());
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.eq_ignore_ascii_case(".git") {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let absolute = entry.path();
            if kind.is_dir() {
                directories.push_back((absolute, depth + 1));
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let Some(path) = absolute.strip_prefix(&base).ok().and_then(Path::to_str) else {
                continue;
            };
            let folded_path = path.to_lowercase();
            let folded_name = name.to_lowercase();
            let rank = if query.is_empty() || folded_path == query {
                0
            } else if folded_name == query {
                1
            } else if folded_name.starts_with(&query) || folded_path.starts_with(&query) {
                2
            } else if folded_name.contains(&query) {
                3
            } else if folded_path.contains(&query) {
                4
            } else {
                continue;
            };
            matches.push((rank, depth, folded_path, path.to_owned()));
            if matches.len() > FILE_SUGGESTIONS {
                matches.pop();
            }
        }
    }
    Ok(matches
        .into_sorted_vec()
        .into_iter()
        .map(|(_, _, _, path)| path)
        .collect())
}

fn read_text(path: &Path) -> Result<ReadFile> {
    let meta = path.metadata().map_err(message)?;
    if !meta.is_file() {
        return Ok(ReadFile::Unsupported {
            message: "The editor can only open text files.",
        });
    }
    if meta.len() <= MAX_FILE {
        let mut bytes = Vec::new();
        fs::File::open(path)
            .map_err(message)?
            .take(MAX_FILE + 1)
            .read_to_end(&mut bytes)
            .map_err(message)?;
        if bytes.len() as u64 <= MAX_FILE {
            if !bytes.contains(&0) {
                if let Ok(content) = String::from_utf8(bytes) {
                    return Ok(ReadFile::Text { content });
                }
            }
            return Ok(ReadFile::Unsupported {
                message: "The editor can only open UTF-8 text files.",
            });
        }
    }
    Ok(ReadFile::Unsupported {
        message: "The editor supports text files up to 2 MiB.",
    })
}

pub fn read(directory: &Path, path: &str) -> Result<ReadFile> {
    read_text(&resolve(directory, path, false)?)
}

pub fn create(directory: &Path, folder: &str, name: &str) -> Result<String> {
    if name.trim().is_empty() || name.contains(['/', '\0']) || relative(name, false).is_err() {
        return Err("Enter a valid file name.".into());
    }

    let parent = resolve(directory, folder, true)?;
    let target = parent.join(name);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                "An item with that name already exists in this folder.".into()
            } else {
                message(error)
            }
        })?;

    Ok(if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{}/{name}", folder.trim_end_matches('/'))
    })
}

#[cfg(target_os = "macos")]
pub fn move_to_trash(directory: &Path, path: &str) -> Result<()> {
    use objc2::rc::autoreleasepool;
    use objc2_foundation::{NSFileManager, NSString, NSURL};

    let target = resolve(directory, path, false)?;
    let kind = target.symlink_metadata().map_err(message)?.file_type();
    if !kind.is_file() && !kind.is_dir() {
        return Err("Only files and folders can be moved to the Trash.".into());
    }
    let target = target.to_str().ok_or("The file path is not valid UTF-8.")?;
    autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(target), kind.is_dir());
        NSFileManager::defaultManager()
            .trashItemAtURL_resultingItemURL_error(&url, None)
            .map_err(|error| error.localizedDescription().to_string())
    })
}

pub fn save(directory: &Path, path: &str, original: &str, content: &str) -> Result<()> {
    if content.len() as u64 > MAX_FILE || content.contains('\0') {
        return Err("The editor supports text files up to 2 MiB.".into());
    }
    let target = resolve(directory, path, false)?;
    let mut temp = tempfile::NamedTempFile::new_in(target.parent().unwrap()).map_err(message)?;
    temp.write_all(content.as_bytes()).map_err(message)?;
    temp.as_file()
        .set_permissions(target.metadata().map_err(message)?.permissions())
        .map_err(message)?;
    temp.as_file().sync_all().map_err(message)?;
    if !matches!(read(directory, path)?, ReadFile::Text { content } if content == original) {
        return Err(
            "The file changed on disk. Copy your edits and reopen the file before saving.".into(),
        );
    }
    temp.persist(&target).map_err(message)?;
    Ok(())
}

pub(crate) fn git(directory: &Path, args: &[&str]) -> Result<std::process::Output> {
    Command::new("git")
        .current_dir(root(directory)?)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .args(args)
        .output()
        .map_err(|e| format!("Git: {e}"))
}

pub fn changes(directory: &Path) -> Result<Changes> {
    let repository = git(directory, &["rev-parse", "--is-inside-work-tree"])?;
    if !repository.status.success() || repository.stdout != b"true\n" {
        return Ok(Changes {
            git: false,
            branch: None,
            files: Vec::new(),
        });
    }
    let branch_output = git(directory, &["branch", "--show-current"])?;
    let branch = String::from_utf8_lossy(&branch_output.stdout)
        .trim()
        .to_owned();
    let output = git(
        directory,
        &[
            "status",
            "--porcelain=v1",
            "--no-renames",
            "-z",
            "--untracked-files=all",
            "--",
            ".",
        ],
    )?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().into());
    }
    // Porcelain v1 uses repo-root paths even when the project is a subdirectory.
    let prefix = git(directory, &["rev-parse", "--show-prefix"])?;
    let prefix = String::from_utf8_lossy(&prefix.stdout);
    let prefix = prefix.strip_suffix('\n').unwrap_or(&prefix);
    let mut files = Vec::new();
    for line in output.stdout.split(|byte| *byte == 0) {
        let [staged, unstaged, b' ', rest @ ..] = line else {
            continue;
        };
        let Some(path) = std::str::from_utf8(rest)
            .ok()
            .and_then(|path| path.strip_prefix(prefix))
        else {
            continue;
        };
        if relative(path, false).is_err() {
            continue;
        }
        // Git reports an untracked nested repository as a single directory, even with -uall.
        if (*staged, *unstaged) == (b'?', b'?') && path.ends_with('/') {
            let nested_changes = resolve(directory, path, false)
                .ok()
                .filter(|nested| nested.join(".git").exists())
                .and_then(|nested| changes(&nested).ok())
                .filter(|nested_changes| !nested_changes.files.is_empty());
            if let Some(nested_changes) = nested_changes {
                files.extend(nested_changes.files.into_iter().map(|mut file| {
                    file.path.insert_str(0, path);
                    file
                }));
                continue;
            }
        }
        files.push(Change {
            path: path.to_owned(),
            staged: *staged as char,
            unstaged: *unstaged as char,
        });
    }
    Ok(Changes {
        git: true,
        branch: Some(if branch.is_empty() {
            "HEAD".into()
        } else {
            branch
        }),
        files,
    })
}

pub fn diff(directory: &Path, path: &str) -> Result<Diff> {
    let relative_path = relative(path, false)?;
    let nested = relative_path
        .ancestors()
        .skip(1)
        .take_while(|ancestor| !ancestor.as_os_str().is_empty())
        .find_map(|ancestor| {
            if !directory.join(ancestor).join(".git").exists() {
                return None;
            }
            let repository = resolve(directory, ancestor.to_str()?, false).ok()?;
            let git_path = relative_path.strip_prefix(ancestor).ok()?.to_str()?;
            Some((repository, git_path))
        });
    let (repository, git_path) = nested
        .as_ref()
        .map_or((directory, path), |(repository, git_path)| {
            (repository.as_path(), *git_path)
        });
    let run = |staged: bool| -> Result<String> {
        let mut args = vec!["diff", "--no-color", "--no-ext-diff", "--no-textconv"];
        if staged {
            args.push("--cached");
        }
        args.extend(["--", git_path]);
        let output = git(repository, &args)?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().into());
        }
        let end = output.stdout.len().min(MAX_FILE as usize);
        let mut text = String::from_utf8_lossy(&output.stdout[..end]).into_owned();
        if end < output.stdout.len() {
            text.push_str("\n… diff truncated to 2 MiB\n");
        }
        Ok(text)
    };
    let staged = run(true)?;
    let mut unstaged = run(false)?;
    if staged.is_empty() && unstaged.is_empty() {
        let status = git(
            repository,
            &[
                "status",
                "--porcelain=v1",
                "--untracked-files=all",
                "--",
                git_path,
            ],
        )?;
        if status.stdout.starts_with(b"?? ") {
            unstaged = match read(directory, path) {
                Ok(ReadFile::Text { content }) if content.is_empty() => {
                    format!("New empty file · {path}")
                }
                Ok(ReadFile::Text { content }) => format!(
                    "+++ b/{path}\n{}",
                    content
                        .lines()
                        .map(|line| format!("+{line}"))
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
                Ok(ReadFile::Unsupported { message }) => format!("New file · {path}\n{message}"),
                Err(error) => format!("New file · {path}\n{error}"),
            };
        }
    }
    Ok(Diff { staged, unstaged })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_hidden_and_ignored_files_without_searching_git_metadata() {
        let folder = tempfile::tempdir().unwrap();
        let project = folder.path().canonicalize().unwrap();
        assert!(git(&project, &["init", "-q"]).unwrap().status.success());
        fs::create_dir(project.join("local")).unwrap();
        fs::write(project.join(".gitignore"), "/local/\n/.notes\n").unwrap();
        fs::write(project.join("local/notes draft.txt"), "").unwrap();
        fs::write(project.join(".notes"), "").unwrap();
        fs::write(project.join("notes draft.txt.example"), "").unwrap();
        fs::write(project.join(".git/notes"), "").unwrap();
        let ignored = git(
            &project,
            &["ls-files", "--others", "--ignored", "--exclude-standard"],
        )
        .unwrap();
        assert!(ignored.status.success());
        assert_eq!(ignored.stdout, b".notes\nlocal/notes draft.txt\n");

        assert_eq!(
            search(&project, "NOTES", || false).unwrap(),
            ["notes draft.txt.example", "local/notes draft.txt", ".notes"]
        );
        assert_eq!(
            search(&project, "./local/notes draft.txt", || false).unwrap(),
            ["local/notes draft.txt"]
        );
    }

    #[test]
    fn creates_empty_files_in_existing_folders_without_overwriting() {
        let folder = tempfile::tempdir().unwrap();
        let project = folder.path().canonicalize().unwrap();
        fs::create_dir(project.join("notes")).unwrap();

        assert_eq!(create(&project, "", ".draft").unwrap(), ".draft");
        let path = create(&project, "notes", "idea draft.txt").unwrap();
        assert_eq!(path, "notes/idea draft.txt");
        assert!(
            matches!(read(&project, &path), Ok(ReadFile::Text { content }) if content.is_empty())
        );
        save(&project, &path, "", "first draft").unwrap();
        assert!(create(&project, "notes", "idea draft.txt").is_err());
        assert_eq!(
            fs::read_to_string(project.join(path)).unwrap(),
            "first draft"
        );
        assert!(create(&project, "", "notes").is_err());
        assert!(create(&project, "missing", "draft").is_err());
        assert!(create(&project, "../", "draft").is_err());
        for name in [
            "",
            " ",
            ".",
            "..",
            ".Git",
            "notes/hidden",
            "draft/",
            "bad\0name",
        ] {
            assert!(create(&project, "", name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn rejects_stale_editor_writes_and_preserves_line_endings() {
        let folder = tempfile::tempdir().unwrap();
        let project = folder.path().canonicalize().unwrap();
        let target = folder.path().join("notes.txt");
        fs::write(&target, "first\r\n").unwrap();
        save(&project, "notes.txt", "first\r\n", "second\r\n").unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "second\r\n");
        assert!(save(&project, "notes.txt", "first\r\n", "stale\r\n").is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "second\r\n");
    }

    #[test]
    fn identifies_files_that_need_an_external_app() {
        let folder = tempfile::tempdir().unwrap();
        let project = folder.path().canonicalize().unwrap();
        fs::File::create(project.join("installer.dmg"))
            .unwrap()
            .set_len(MAX_FILE + 1)
            .unwrap();
        fs::write(project.join("small.dmg"), b"\x00\xff").unwrap();
        fs::write(project.join("notes.txt"), "A text file").unwrap();

        assert!(matches!(
            read(&project, "installer.dmg"),
            Ok(ReadFile::Unsupported { .. })
        ));
        assert!(matches!(
            read(&project, "small.dmg"),
            Ok(ReadFile::Unsupported { .. })
        ));
        assert!(
            matches!(read(&project, "notes.txt"), Ok(ReadFile::Text { content }) if content == "A text file")
        );
        assert!(read(&project, "missing.txt").is_err());
    }

    #[test]
    #[cfg(unix)]
    fn rejects_paths_and_links_outside_the_project() {
        let outside = tempfile::tempdir().unwrap();
        let within = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("note"), "original").unwrap();
        std::os::unix::fs::symlink(outside.path(), within.path().join("outside")).unwrap();
        let project = within.path().canonicalize().unwrap();
        assert!(list(&project, "").unwrap().is_empty());
        assert!(search(&project, "note", || false).unwrap().is_empty());
        assert!(list(&project, "outside").is_err());
        assert!(read(&project, "outside/note").is_err());
        assert!(save(&project, "outside/note", "original", "updated").is_err());
        assert!(read(&project, "../note").is_err());
        assert!(create(&project, "outside", "new").is_err());
        assert!(!outside.path().join("new").exists());
        std::os::unix::fs::symlink(outside.path().join("missing"), project.join("link")).unwrap();
        assert!(create(&project, "", "link").is_err());
        assert!(!outside.path().join("missing").exists());
        assert_eq!(
            fs::read_to_string(outside.path().join("note")).unwrap(),
            "original"
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn refuses_to_trash_the_workspace_git_metadata_or_symlinks() {
        let folder = tempfile::tempdir().unwrap();
        let project = folder.path().canonicalize().unwrap();
        fs::create_dir(project.join(".git")).unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("note"), "original").unwrap();
        std::os::unix::fs::symlink(outside.path(), project.join("outside")).unwrap();

        for path in ["", ".", "..", ".git", ".GIT", "outside", "outside/note"] {
            assert!(move_to_trash(&project, path).is_err(), "{path:?}");
        }
        assert!(project.join(".git").is_dir());
        assert_eq!(
            fs::read_to_string(outside.path().join("note")).unwrap(),
            "original"
        );
    }

    #[test]
    fn lists_and_diffs_staged_unstaged_and_new_files_in_project_subfolder() {
        let repo = tempfile::tempdir().unwrap();
        let top = repo.path().canonicalize().unwrap();
        assert!(git(&top, &["init", "-q"]).unwrap().status.success());
        let subfolder = repo.path().join("settings");
        fs::create_dir(&subfolder).unwrap();
        let project = subfolder.canonicalize().unwrap();
        let target = subfolder.join("local.ini");
        fs::write(&target, "value=staged\n").unwrap();
        assert!(git(&top, &["add", "settings/local.ini"])
            .unwrap()
            .status
            .success());
        fs::write(&target, "value=workdir\n").unwrap();
        fs::write(repo.path().join("elsewhere.ini"), "outside the project").unwrap();
        fs::write(subfolder.join("new.txt"), "new").unwrap();

        let changes = changes(&project).unwrap();
        assert_eq!(changes.files.len(), 2);
        let local = changes
            .files
            .iter()
            .find(|file| file.path == "local.ini")
            .unwrap();
        assert_eq!((local.staged, local.unstaged), ('A', 'M'));
        let result = diff(&project, "local.ini").unwrap();
        assert!(result.staged.contains("+value=staged"));
        assert!(result.unstaged.contains("+value=workdir"));
        assert!(diff(&project, "new.txt").unwrap().unstaged.contains("+new"));
    }

    #[test]
    fn lists_and_diffs_files_inside_an_untracked_repository() {
        let folder = tempfile::tempdir().unwrap();
        let workspace = folder.path().canonicalize().unwrap();
        let nested = workspace.join("projects/app");
        fs::create_dir_all(nested.join("src")).unwrap();
        for directory in [&workspace, &nested] {
            assert!(git(directory, &["init", "-q"]).unwrap().status.success());
        }
        fs::write(workspace.join("AGENTS.md"), "workspace").unwrap();
        fs::write(nested.join(".gitignore"), "ignored.txt\n").unwrap();
        fs::write(nested.join("src/local settings.txt"), "original\n").unwrap();
        assert!(git(&nested, &["add", "."]).unwrap().status.success());
        assert!(git(
            &nested,
            &[
                "-c",
                "user.name=Kraiven",
                "-c",
                "user.email=kraiven@example.invalid",
                "-c",
                "core.hooksPath=/dev/null",
                "commit",
                "-qm",
                "Initial files",
                "--no-gpg-sign",
            ],
        )
        .unwrap()
        .status
        .success());
        fs::write(nested.join("src/local settings.txt"), "staged\n").unwrap();
        assert!(git(&nested, &["add", "src/local settings.txt"])
            .unwrap()
            .status
            .success());
        fs::remove_dir_all(nested.join("src")).unwrap();
        fs::write(nested.join("new.txt"), "new\n").unwrap();
        fs::write(nested.join("ignored.txt"), "ignored\n").unwrap();

        let changes = changes(&workspace).unwrap();
        let mut files: Vec<_> = changes
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.staged, file.unstaged))
            .collect();
        files.sort_unstable();
        assert_eq!(
            files,
            [
                ("AGENTS.md", '?', '?'),
                ("projects/app/new.txt", '?', '?'),
                ("projects/app/src/local settings.txt", 'M', 'D'),
            ],
        );
        let local = diff(&workspace, "projects/app/src/local settings.txt").unwrap();
        assert!(local.staged.contains("+staged"));
        assert!(local.unstaged.contains("-staged"));
        let new = diff(&workspace, "projects/app/new.txt").unwrap();
        assert!(new.unstaged.contains("+++ b/projects/app/new.txt\n+new"));
    }
}
