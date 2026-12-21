use crate::{background, files, message, AppState, Result};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{ipc::Response, AppHandle, Manager, State};
use tokio::{io::unix::AsyncFd, sync::watch};
use uuid::Uuid;

struct Session {
    master: Mutex<Box<dyn MasterPty + Send>>,
    io: AsyncFd<File>,
    child: Mutex<Option<Box<dyn Child + Send + Sync>>>,
    closed: watch::Sender<bool>,
}

impl Session {
    fn spawn(command: CommandBuilder, size: PtySize) -> Result<Self> {
        let pair = native_pty_system().openpty(size).map_err(message)?;
        let fd = pair
            .master
            .as_raw_fd()
            .ok_or("The terminal has no PTY descriptor.")?;
        // The PTY master owns this descriptor until we have duplicated it for Tokio.
        let file = File::from(
            unsafe { BorrowedFd::borrow_raw(fd) }
                .try_clone_to_owned()
                .map_err(message)?,
        );
        let fd = file.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags == -1 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1
        {
            return Err(message(io::Error::last_os_error()));
        }
        // AsyncFd owns the File, so the registered descriptor remains valid until deregistration.
        let io = unsafe { AsyncFd::register(file) }.map_err(message)?;
        let child = pair.slave.spawn_command(command).map_err(message)?;
        Ok(Self {
            master: Mutex::new(pair.master),
            io,
            child: Mutex::new(Some(child)),
            closed: watch::Sender::new(false),
        })
    }

    async fn read(&self) -> io::Result<Vec<u8>> {
        let mut closed = self.closed.subscribe();
        let mut output = vec![0; 16 * 1024];
        let length = tokio::select! {
            biased;
            _ = closed.wait_for(|closed| *closed) => 0,
            result = self.io.async_io(tokio::io::Interest::READABLE, |mut file| file.read(&mut output)) => {
                match result {
                    // Unix PTYs can report EIO when the slave closes.
                    Err(error) if error.raw_os_error() == Some(libc::EIO) => 0,
                    result => result?,
                }
            }
        };
        output.truncate(length);
        Ok(output)
    }

    async fn write(&self, mut data: &[u8]) -> io::Result<()> {
        let mut closed = self.closed.subscribe();
        while !data.is_empty() {
            let written = tokio::select! {
                biased;
                _ = closed.wait_for(|closed| *closed) => return Ok(()),
                result = self.io.async_io(tokio::io::Interest::WRITABLE, |mut file| file.write(data)) => result?,
            };
            if written == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            data = &data[written..];
        }
        Ok(())
    }

    fn close(&self) {
        self.closed.send_replace(true);
        if let Some(mut child) = self.child.lock().unwrap().take() {
            if matches!(child.try_wait(), Ok(None)) {
                if let Some(group) = self
                    .master
                    .lock()
                    .unwrap()
                    .process_group_leader()
                    .filter(|group| *group > 1)
                {
                    // A job-control shell can delegate the foreground to a separate group.
                    unsafe { libc::kill(-group, libc::SIGHUP) };
                }
                if child.kill().is_ok() {
                    let _ = child.wait();
                }
            }
        }
    }

    async fn exit(&self) -> Result<TerminalExit> {
        let mut closed = self.closed.subscribe();
        loop {
            {
                let mut child = self.child.lock().unwrap();
                if let Some(process) = child.as_mut() {
                    if let Some(status) = process.try_wait().map_err(message)? {
                        child.take();
                        return Ok(TerminalExit {
                            code: status.exit_code(),
                            signal: status.signal().map(str::to_owned),
                        });
                    }
                } else {
                    return Err("The terminal has closed.".into());
                }
            }
            tokio::select! {
                _ = closed.wait_for(|closed| *closed) => return Err("The terminal has closed.".into()),
                _ = tokio::time::sleep(Duration::from_millis(25)) => {}
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

type Sessions = HashMap<String, Arc<Session>>;

pub struct Terminals(Mutex<Option<Sessions>>);

impl Default for Terminals {
    fn default() -> Self {
        Self(Mutex::new(Some(HashMap::new())))
    }
}

impl Terminals {
    fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.0.lock().unwrap().as_ref()?.get(id).cloned()
    }

    pub fn shutdown(&self) {
        let sessions = self.0.lock().unwrap().take();
        if let Some(sessions) = sessions {
            for session in sessions.into_values() {
                session.close();
            }
        }
    }
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols: cols.max(1),
        rows: rows.max(1),
        pixel_width: 0,
        pixel_height: 0,
    }
}

#[derive(Deserialize)]
pub struct SavedCommand {
    command: String,
    directory: String,
}

#[derive(Serialize)]
pub struct TerminalExit {
    code: u32,
    signal: Option<String>,
}

fn command_directory(root: &Path, directory: &str) -> Result<PathBuf> {
    let mut relative = PathBuf::new();
    for part in Path::new(directory).components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => relative.push(name),
            Component::ParentDir if relative.pop() => {}
            _ => {
                return Err(format!(
                    "Working directory “{directory}” must be inside the project."
                ))
            }
        }
    }
    let requested = root.join(relative);
    let resolved = requested.canonicalize().map_err(|error| {
        format!(
            "Cannot open working directory “{}”: {error}",
            requested.display()
        )
    })?;
    if !resolved.starts_with(root) {
        return Err(format!(
            "Working directory “{}” points outside the project.",
            requested.display()
        ));
    }
    if !resolved.is_dir() {
        return Err(format!("“{}” is not a directory.", requested.display()));
    }
    Ok(resolved)
}

fn saved_command(root: &Path, run: SavedCommand) -> Result<CommandBuilder> {
    if run.command.trim().is_empty() {
        return Err("Enter a command to run.".into());
    }
    let directory = command_directory(root, &run.directory)?;
    let shell = CommandBuilder::new_default_prog().get_shell();
    let mut command = CommandBuilder::new("/bin/sh");
    // Pass all user text as arguments. The wrapper also guards against portable-pty
    // falling back to the home directory if the chosen directory has just disappeared.
    command.args([
        "-c",
        r#"cd -P -- "$1" && exec "$2" -ilc "$3""#,
        "kraiven-command",
    ]);
    command.arg(&directory);
    command.arg(shell);
    command.arg(run.command);
    command.cwd(directory);
    Ok(command)
}

#[tauri::command]
pub async fn start_terminal(
    app: AppHandle,
    project_id: String,
    cols: u16,
    rows: u16,
    run: Option<SavedCommand>,
) -> Result<String> {
    background(move || {
        let state = app.state::<AppState>();
        let project = state.store.project(&project_id)?;
        if project.archived {
            return Err("Project not found.".into());
        }
        let root = files::root(&project.path)?;
        let mut command = if let Some(run) = run {
            saved_command(&root, run)?
        } else {
            let mut command = CommandBuilder::new_default_prog();
            command.cwd(root);
            command
        };
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        // A GUI launch can have no locale, in which case programs may default to ASCII.
        if ["LC_ALL", "LC_CTYPE", "LANG"]
            .iter()
            .all(|key| command.get_env(key).is_none())
        {
            command.env("LANG", "en_US.UTF-8");
        }
        let session = Arc::new(Session::spawn(command, size(cols, rows))?);
        let id = Uuid::new_v4().to_string();
        state
            .terminals
            .0
            .lock()
            .unwrap()
            .as_mut()
            .ok_or("Kraiven is closing.")?
            .insert(id.clone(), session);
        Ok(id)
    })
    .await
}

#[tauri::command]
pub async fn terminal_exit(state: State<'_, AppState>, id: String) -> Result<TerminalExit> {
    let session = state.terminals.get(&id).ok_or("The terminal has closed.")?;
    session.exit().await
}

#[tauri::command]
pub async fn read_terminal(state: State<'_, AppState>, id: String) -> Result<Response> {
    let data = match state.terminals.get(&id) {
        Some(session) => session.read().await.map_err(message)?,
        None => Vec::new(),
    };
    Ok(Response::new(data))
}

#[tauri::command]
pub async fn write_terminal(state: State<'_, AppState>, id: String, data: Vec<u8>) -> Result<()> {
    if let Some(session) = state.terminals.get(&id) {
        session.write(&data).await.map_err(message)?;
    }
    Ok(())
}

#[tauri::command]
pub fn resize_terminal(state: State<'_, AppState>, id: String, cols: u16, rows: u16) -> Result<()> {
    if let Some(session) = state.terminals.get(&id) {
        session
            .master
            .lock()
            .unwrap()
            .resize(size(cols, rows))
            .map_err(message)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn close_terminal(app: AppHandle, id: String) -> Result<()> {
    background(move || {
        let session = app
            .state::<AppState>()
            .terminals
            .0
            .lock()
            .unwrap()
            .as_mut()
            .and_then(|sessions| sessions.remove(&id));
        if let Some(session) = session {
            session.close();
        }
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_command_uses_relative_directory_and_reports_exit_status() {
        tauri::async_runtime::block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                let directory = tempfile::tempdir().unwrap();
                let root = directory.path().canonicalize().unwrap();
                let app = root.join("app with spaces");
                std::fs::create_dir(&app).unwrap();
                let command = saved_command(
                    &root,
                    SavedCommand {
                        command: "pwd -P; exit 7".into(),
                        directory: "./app with spaces".into(),
                    },
                )
                .unwrap();
                let session = Session::spawn(command, size(80, 24)).unwrap();
                let mut output = Vec::new();
                loop {
                    let chunk = session.read().await.unwrap();
                    if chunk.is_empty() {
                        break;
                    }
                    output.extend(chunk);
                }
                assert!(String::from_utf8_lossy(&output).contains(app.to_str().unwrap()));
                assert_eq!(session.exit().await.unwrap().code, 7);
            })
            .await
            .unwrap();
        });
    }

    #[test]
    fn saved_command_rejects_missing_and_outside_directories() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path().canonicalize().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("outside")).unwrap();
        assert_eq!(command_directory(&root, "").unwrap(), root);
        for directory in ["missing", "../outside", "outside", "/tmp"] {
            assert!(command_directory(&root, directory).is_err(), "{directory}");
        }
    }

    #[test]
    fn terminal_uses_project_directory_and_pty_dimensions() {
        tauri::async_runtime::block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                let directory = tempfile::tempdir().unwrap();
                let path = directory.path().canonicalize().unwrap();
                let mut command = CommandBuilder::new("/bin/sh");
                command.arg("-i");
                command.cwd(&path);
                let session = Session::spawn(command, size(80, 24)).unwrap();
                session
                    .master
                    .lock()
                    .unwrap()
                    .resize(size(100, 30))
                    .unwrap();
                session
                    .write(b"printf 'cwd=%s\\n' \"$(pwd -P)\"; stty size; exit\n")
                    .await
                    .unwrap();

                let mut output = Vec::new();
                loop {
                    let chunk = session.read().await.unwrap();
                    if chunk.is_empty() {
                        break;
                    }
                    output.extend(chunk);
                }
                let output = String::from_utf8_lossy(&output);
                assert!(
                    output.contains(&format!("cwd={}", path.display())),
                    "{output}"
                );
                assert!(output.contains("30 100"), "{output}");
            })
            .await
            .unwrap();
        });
    }
}
