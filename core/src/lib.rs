pub mod chat_images;
pub mod codex;
pub mod files;
mod history;
pub mod rewind;
pub mod store;
#[cfg(unix)]
pub mod terminal;
pub mod usage;

use codex::Codex;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use store::{message, PermissionMode, Project, ProjectGroup, Store};
use tokio::sync::mpsc;
use url::Url;

pub use store::Result;

mod desktop;

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<Store>,
    pub codex: Arc<Codex>,
    pub usage: Arc<usage::UsageIndex>,
    pub(crate) codex_events: Arc<codex::Events>,
    file_search: Arc<AtomicU64>,
    #[cfg(unix)]
    pub terminals: Arc<terminal::Terminals>,
}

impl AppState {
    pub fn open(root: PathBuf) -> Result<Self> {
        let store = Store::open(root)?;
        if let Err(error) = store.rewind_dir().and_then(|dir| rewind::maintain(&dir)) {
            eprintln!("Could not compact file checkpoints: {error}");
        }
        Ok(Self {
            store: Arc::new(store),
            codex: Arc::default(),
            usage: Arc::default(),
            codex_events: Arc::default(),
            file_search: Arc::default(),
            #[cfg(unix)]
            terminals: Arc::default(),
        })
    }

    pub fn default_data_dir() -> Result<PathBuf> {
        desktop::default_data_dir()
    }

    pub fn subscribe_codex(&self) -> mpsc::UnboundedReceiver<Value> {
        self.codex_events.subscribe()
    }

    pub fn shutdown(&self) {
        #[cfg(unix)]
        self.terminals.shutdown();
        self.codex.shutdown();
    }
}

fn runtime() -> Result<&'static tokio::runtime::Runtime> {
    static RUNTIME: OnceLock<Result<tokio::runtime::Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .thread_name("kraiven-core")
                .enable_all()
                .build()
                .map_err(message)
        })
        .as_ref()
        .map_err(Clone::clone)
}

async fn background<T: Send + 'static>(
    task: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    runtime()?.spawn_blocking(task).await.map_err(message)?
}

pub fn workspace(state: &AppState) -> store::Data {
    state.store.snapshot()
}

pub fn set_permission_mode(state: &AppState, mode: PermissionMode) -> Result<()> {
    state.store.set_permission_mode(mode)
}

pub async fn add_project(
    state: &AppState,
    path: PathBuf,
    group_id: Option<String>,
) -> Result<Project> {
    let state = state.clone();
    background(move || {
        let path = path.canonicalize().map_err(message)?;
        if !path.is_dir() {
            return Err("Select a folder.".into());
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Local project")
            .to_owned();
        state.store.update(|data| {
            if let Some(id) = &group_id {
                if !data.project_groups.iter().any(|group| &group.id == id) {
                    return Err("Project folder not found.".into());
                }
            }
            if let Some(project) = data
                .projects
                .iter_mut()
                .find(|project| project.path == path)
            {
                project.archived = false;
                if group_id.is_some() {
                    project.group_id = group_id;
                }
                return Ok(project.clone());
            }
            let project = Project {
                id: uuid::Uuid::new_v4().to_string(),
                name,
                path,
                group_id,
                default_account: None,
                inherit_account: None,
                default_model: None,
                default_effort: None,
                inherit_model: None,
                inherit_effort: None,
                archived: false,
            };
            data.projects.push(project.clone());
            Ok(project)
        })
    })
    .await
}

pub fn create_project_group(state: &AppState, name: String) -> Result<ProjectGroup> {
    let name = validate_project_name(&name)?;
    state.store.update(|data| {
        let group = ProjectGroup {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            default_account: None,
            default_model: None,
            default_effort: None,
        };
        data.project_groups.push(group.clone());
        Ok(group)
    })
}

pub fn rename_project_group(
    state: &AppState,
    group_id: String,
    name: String,
) -> Result<ProjectGroup> {
    let name = validate_project_name(&name)?;
    state.store.update(|data| {
        let group = data
            .project_groups
            .iter_mut()
            .find(|group| group.id == group_id)
            .ok_or("Project folder not found.")?;
        group.name = name.into();
        Ok(group.clone())
    })
}

pub fn remove_project_group(state: &AppState, group_id: String) -> Result<()> {
    state.store.update(|data| {
        data.project_groups.retain(|group| group.id != group_id);
        for project in &mut data.projects {
            if project.group_id.as_deref() == Some(&group_id) {
                project.group_id = None;
            }
        }
        Ok(())
    })
}

pub fn move_project(
    state: &AppState,
    project_id: String,
    group_id: Option<String>,
) -> Result<Project> {
    state.store.update(|data| {
        if let Some(id) = &group_id {
            if !data.project_groups.iter().any(|group| &group.id == id) {
                return Err("Project folder not found.".into());
            }
        }
        let project = data
            .projects
            .iter_mut()
            .find(|project| project.id == project_id && !project.archived)
            .ok_or("Project not found.")?;
        project.group_id = group_id;
        Ok(project.clone())
    })
}

fn validate_project_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err("Enter a name of up to 100 characters.".into());
    }
    Ok(name)
}

pub fn rename_project(state: &AppState, project_id: String, name: String) -> Result<()> {
    let name = validate_project_name(&name)?;
    state.store.update(|data| {
        let project = data
            .projects
            .iter_mut()
            .find(|p| p.id == project_id)
            .ok_or("Project not found.")?;
        project.name = name.into();
        Ok(())
    })
}

pub fn archive_project(state: &AppState, project_id: String) -> Result<()> {
    state.store.update(|data| {
        let project = data
            .projects
            .iter_mut()
            .find(|p| p.id == project_id)
            .ok_or("Project not found.")?;
        project.archived = true;
        Ok(())
    })
}

pub async fn update_chat(
    state: &AppState,
    chat_id: String,
    title: Option<String>,
    archived: Option<bool>,
) -> Result<store::Chat> {
    let state = state.clone();
    background(move || {
        let title = title.as_deref().map(str::trim);
        if title.is_some_and(|name| name.is_empty() || name.chars().count() > 100) {
            return Err("Enter a chat name of up to 100 characters.".into());
        }
        let chat = state.store.chat(&chat_id)?;
        if archived == Some(true) && state.codex.chat_is_running(&chat.account_id, &chat_id) {
            return Err("Stop the task before archiving this chat.".into());
        }
        state.store.update(|data| {
            let chat = data
                .chats
                .iter_mut()
                .find(|chat| chat.id == chat_id)
                .ok_or("Chat not found.")?;
            if let Some(title) = title {
                chat.title = title.into();
            }
            if let Some(archived) = archived {
                chat.archived = archived;
            }
            Ok(chat.clone())
        })
    })
    .await
}

pub async fn standalone_folder(state: &AppState) -> Result<PathBuf> {
    let state = state.clone();
    background(move || files::root(&state.store.workspace_dir(None)?)).await
}

pub async fn reveal_project_item(
    state: &AppState,
    project_id: Option<String>,
    path: String,
) -> Result<()> {
    let state = state.clone();
    background(move || {
        let directory = state.store.workspace_dir(project_id.as_deref())?;
        let item = files::resolve(&directory, &path, true)?;
        desktop::reveal(&item)
    })
    .await
}

pub async fn open_file_externally(
    state: &AppState,
    project_id: Option<String>,
    path: String,
) -> Result<()> {
    let state = state.clone();
    background(move || {
        let target = if Path::new(&path).is_absolute() {
            Path::new(&path).canonicalize().map_err(message)?
        } else {
            let directory = state.store.workspace_dir(project_id.as_deref())?;
            files::resolve(&directory, &path, false)?
        };
        let kind = target.metadata().map_err(message)?.file_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err("Only files and folders can be opened.".into());
        }
        let target = target.to_str().ok_or("The file path is not valid UTF-8.")?;
        desktop::open(target)
    })
    .await
}

pub fn open_web_link(_state: &AppState, url: String) -> Result<()> {
    let url = Url::parse(&url).map_err(message)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Only HTTP and HTTPS links without credentials can be opened.".into());
    }
    desktop::open(url.as_str())
}

pub fn set_default_account(
    state: &AppState,
    project_id: String,
    account_id: Option<String>,
    inherit_account: bool,
) -> Result<Project> {
    state.store.update(|data| {
        let account_id = if inherit_account { None } else { account_id };
        validate_default_account(data, account_id.as_deref())?;
        let project = data
            .projects
            .iter_mut()
            .find(|p| p.id == project_id)
            .ok_or("Project not found.")?;
        project.default_account = account_id;
        project.inherit_account = Some(inherit_account);
        Ok(project.clone())
    })
}

pub fn set_project_group_default_account(
    state: &AppState,
    group_id: String,
    account_id: Option<String>,
) -> Result<ProjectGroup> {
    state.store.update(|data| {
        validate_default_account(data, account_id.as_deref())?;
        let group = data
            .project_groups
            .iter_mut()
            .find(|group| group.id == group_id)
            .ok_or("Project folder not found.")?;
        group.default_account = account_id;
        Ok(group.clone())
    })
}

fn validate_default_account(data: &store::Data, account_id: Option<&str>) -> Result<()> {
    if account_id.is_some_and(|id| !data.accounts.iter().any(|account| account.id == id)) {
        return Err("Profile not found.".into());
    }
    Ok(())
}

pub fn set_project_model_defaults(
    state: &AppState,
    project_id: String,
    model: Option<String>,
    effort: Option<String>,
    inherit_model: bool,
    inherit_effort: bool,
) -> Result<Project> {
    state.store.update(|data| {
        let project = data
            .projects
            .iter_mut()
            .find(|project| project.id == project_id)
            .ok_or("Project not found.")?;
        project.default_model = if inherit_model { None } else { model };
        project.default_effort = if inherit_effort { None } else { effort };
        project.inherit_model = Some(inherit_model);
        project.inherit_effort = Some(inherit_effort);
        Ok(project.clone())
    })
}

pub fn set_project_group_model_defaults(
    state: &AppState,
    group_id: String,
    model: Option<String>,
    effort: Option<String>,
) -> Result<ProjectGroup> {
    state.store.update(|data| {
        let group = data
            .project_groups
            .iter_mut()
            .find(|group| group.id == group_id)
            .ok_or("Project folder not found.")?;
        group.default_model = model;
        group.default_effort = effort;
        Ok(group.clone())
    })
}

pub async fn list_files(
    state: &AppState,
    project_id: Option<String>,
    path: String,
) -> Result<Vec<files::Entry>> {
    let state = state.clone();
    background(move || files::list(&state.store.workspace_dir(project_id.as_deref())?, &path)).await
}

pub async fn search_files(
    state: &AppState,
    project_id: Option<String>,
    query: String,
) -> Result<Vec<String>> {
    let search = state.file_search.fetch_add(1, Ordering::Relaxed) + 1;
    let state = state.clone();
    background(move || {
        let directory = state.store.workspace_dir(project_id.as_deref())?;
        files::search(&directory, &query, || {
            state.file_search.load(Ordering::Relaxed) != search
        })
    })
    .await
}

pub async fn move_to_trash(
    state: &AppState,
    project_id: Option<String>,
    path: String,
) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let state = state.clone();
        background(move || {
            let directory = state.store.workspace_dir(project_id.as_deref())?;
            files::move_to_trash(&directory, &path)
        })
        .await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (state, project_id, path);
        Err("Moving items to the Trash is available on macOS.".into())
    }
}

pub async fn read_chat_image(state: &AppState, chat_id: String, path: String) -> Result<String> {
    let state = state.clone();
    background(move || {
        let chat = state.store.chat(&chat_id)?;
        let directory = state.store.workspace_dir(chat.project_id.as_deref())?;
        let profile = state.store.profile_path(&chat.account_id)?;
        chat_images::read_local(&directory, &profile, &path)
    })
    .await
}

pub async fn read_file(
    state: &AppState,
    project_id: Option<String>,
    path: String,
) -> Result<files::ReadFile> {
    let state = state.clone();
    background(move || files::read(&state.store.workspace_dir(project_id.as_deref())?, &path)).await
}

pub async fn create_file(
    state: &AppState,
    project_id: Option<String>,
    folder: String,
    name: String,
) -> Result<String> {
    let state = state.clone();
    background(move || {
        files::create(
            &state.store.workspace_dir(project_id.as_deref())?,
            &folder,
            &name,
        )
    })
    .await
}

pub async fn save_file(
    state: &AppState,
    project_id: Option<String>,
    path: String,
    original: String,
    content: String,
) -> Result<()> {
    let state = state.clone();
    background(move || {
        files::save(
            &state.store.workspace_dir(project_id.as_deref())?,
            &path,
            &original,
            &content,
        )
    })
    .await
}

pub async fn git_changes(state: &AppState, project_id: Option<String>) -> Result<files::Changes> {
    let state = state.clone();
    background(move || files::changes(&state.store.workspace_dir(project_id.as_deref())?)).await
}

pub async fn git_diff(
    state: &AppState,
    project_id: Option<String>,
    path: String,
) -> Result<files::Diff> {
    let state = state.clone();
    background(move || files::diff(&state.store.workspace_dir(project_id.as_deref())?, &path)).await
}

pub async fn usage_report(state: &AppState) -> Result<usage::UsageReport> {
    let state = state.clone();
    background(move || state.usage.report(&state.store)).await
}

pub async fn codex_action(state: &AppState, action: codex::Action) -> Result<Value> {
    let state = state.clone();
    background(move || state.codex.run(&state, &state.store, action)).await
}
