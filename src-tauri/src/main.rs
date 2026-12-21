#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod chat_images;
mod codex;
mod files;
mod store;
#[cfg(unix)]
mod terminal;
mod usage;

use codex::Codex;
use serde_json::Value;
use std::path::{Path, PathBuf};
use store::{message, PermissionMode, Project, ProjectGroup, Result, Store};
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_window_state::StateFlags;

struct AppState {
    store: Store,
    codex: Codex,
    usage: usage::UsageIndex,
    #[cfg(unix)]
    terminals: terminal::Terminals,
}

async fn background<T: Send + 'static>(
    task: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(message)?
}

#[tauri::command]
fn workspace(state: tauri::State<AppState>) -> store::Data {
    state.store.snapshot()
}

#[tauri::command]
fn set_permission_mode(state: tauri::State<AppState>, mode: PermissionMode) -> Result<()> {
    state.store.set_permission_mode(mode)
}

#[tauri::command]
async fn add_project(app: AppHandle, path: PathBuf, group_id: Option<String>) -> Result<Project> {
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
        app.state::<AppState>().store.update(|data| {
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

#[tauri::command]
fn create_project_group(state: tauri::State<AppState>, name: String) -> Result<ProjectGroup> {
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

#[tauri::command]
fn rename_project_group(
    state: tauri::State<AppState>,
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

#[tauri::command]
fn remove_project_group(state: tauri::State<AppState>, group_id: String) -> Result<()> {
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

#[tauri::command]
fn move_project(
    state: tauri::State<AppState>,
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

#[tauri::command]
fn rename_project(state: tauri::State<AppState>, project_id: String, name: String) -> Result<()> {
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

#[tauri::command]
fn archive_project(state: tauri::State<AppState>, project_id: String) -> Result<()> {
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

#[tauri::command]
async fn update_chat(
    app: AppHandle,
    chat_id: String,
    title: Option<String>,
    archived: Option<bool>,
) -> Result<store::Chat> {
    background(move || {
        let title = title.as_deref().map(str::trim);
        if title.is_some_and(|name| name.is_empty() || name.chars().count() > 100) {
            return Err("Enter a chat name of up to 100 characters.".into());
        }
        let state = app.state::<AppState>();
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

#[tauri::command]
async fn standalone_folder(app: AppHandle) -> Result<PathBuf> {
    background(move || files::root(&app.state::<AppState>().store.workspace_dir(None)?)).await
}

#[tauri::command]
async fn reveal_project_item(
    app: AppHandle,
    project_id: Option<String>,
    path: String,
) -> Result<()> {
    background(move || {
        let directory = app
            .state::<AppState>()
            .store
            .workspace_dir(project_id.as_deref())?;
        let item = files::resolve(&directory, &path, true)?;
        app.opener().reveal_item_in_dir(item).map_err(message)
    })
    .await
}

#[tauri::command]
async fn open_file_externally(
    app: AppHandle,
    project_id: Option<String>,
    path: String,
) -> Result<()> {
    background(move || {
        let target = if Path::new(&path).is_absolute() {
            Path::new(&path).canonicalize().map_err(message)?
        } else {
            let directory = app
                .state::<AppState>()
                .store
                .workspace_dir(project_id.as_deref())?;
            files::resolve(&directory, &path, false)?
        };
        let kind = target.metadata().map_err(message)?.file_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err("Only files and folders can be opened.".into());
        }
        let target = target.to_str().ok_or("The file path is not valid UTF-8.")?;
        app.opener()
            .open_path(target, None::<&str>)
            .map_err(message)
    })
    .await
}

#[tauri::command]
fn open_web_link(app: AppHandle, url: String) -> Result<()> {
    let url = tauri::Url::parse(&url).map_err(message)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Only HTTP and HTTPS links without credentials can be opened.".into());
    }
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(message)
}

#[tauri::command]
fn set_default_account(
    state: tauri::State<AppState>,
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

#[tauri::command]
fn set_project_group_default_account(
    state: tauri::State<AppState>,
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

#[tauri::command]
fn set_project_model_defaults(
    state: tauri::State<AppState>,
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

#[tauri::command]
fn set_project_group_model_defaults(
    state: tauri::State<AppState>,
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

#[tauri::command]
async fn list_files(
    app: AppHandle,
    project_id: Option<String>,
    path: String,
) -> Result<Vec<files::Entry>> {
    background(move || {
        files::list(
            &app.state::<AppState>()
                .store
                .workspace_dir(project_id.as_deref())?,
            &path,
        )
    })
    .await
}

#[tauri::command]
async fn move_to_trash(app: AppHandle, project_id: Option<String>, path: String) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        background(move || {
            let directory = app
                .state::<AppState>()
                .store
                .workspace_dir(project_id.as_deref())?;
            files::move_to_trash(&directory, &path)
        })
        .await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, project_id, path);
        Err("Moving items to the Trash is available on macOS.".into())
    }
}

#[tauri::command]
async fn read_chat_image(app: AppHandle, chat_id: String, path: String) -> Result<String> {
    background(move || {
        let state = app.state::<AppState>();
        let chat = state.store.chat(&chat_id)?;
        let directory = state.store.workspace_dir(chat.project_id.as_deref())?;
        let profile = state.store.profile_path(&chat.account_id)?;
        chat_images::read_local(&directory, &profile, &path)
    })
    .await
}

#[tauri::command]
async fn read_file(
    app: AppHandle,
    project_id: Option<String>,
    path: String,
) -> Result<files::ReadFile> {
    background(move || {
        files::read(
            &app.state::<AppState>()
                .store
                .workspace_dir(project_id.as_deref())?,
            &path,
        )
    })
    .await
}

#[tauri::command]
async fn create_file(
    app: AppHandle,
    project_id: Option<String>,
    folder: String,
    name: String,
) -> Result<String> {
    background(move || {
        files::create(
            &app.state::<AppState>()
                .store
                .workspace_dir(project_id.as_deref())?,
            &folder,
            &name,
        )
    })
    .await
}

#[tauri::command]
async fn save_file(
    app: AppHandle,
    project_id: Option<String>,
    path: String,
    original: String,
    content: String,
) -> Result<()> {
    background(move || {
        files::save(
            &app.state::<AppState>()
                .store
                .workspace_dir(project_id.as_deref())?,
            &path,
            &original,
            &content,
        )
    })
    .await
}

#[tauri::command]
async fn git_changes(app: AppHandle, project_id: Option<String>) -> Result<files::Changes> {
    background(move || {
        files::changes(
            &app.state::<AppState>()
                .store
                .workspace_dir(project_id.as_deref())?,
        )
    })
    .await
}

#[tauri::command]
async fn git_diff(app: AppHandle, project_id: Option<String>, path: String) -> Result<files::Diff> {
    background(move || {
        files::diff(
            &app.state::<AppState>()
                .store
                .workspace_dir(project_id.as_deref())?,
            &path,
        )
    })
    .await
}

#[tauri::command]
async fn usage_report(app: AppHandle) -> Result<usage::UsageReport> {
    background(move || {
        let state = app.state::<AppState>();
        state.usage.report(&state.store)
    })
    .await
}

#[tauri::command]
async fn codex_action(app: AppHandle, action: codex::Action) -> Result<Value> {
    background(move || {
        let state = app.state::<AppState>();
        state.codex.run(&app, &state.store, action)
    })
    .await
}

#[cfg(target_os = "macos")]
fn install_tab_menu(app: &tauri::App) -> std::result::Result<(), Box<dyn std::error::Error>> {
    use tauri::menu::{Menu, MenuItem, MenuItemKind, WINDOW_SUBMENU_ID};
    use tauri::Emitter;

    let menu = Menu::default(app.handle())?;
    let file = menu
        .items()?
        .into_iter()
        .find_map(|item| match item {
            MenuItemKind::Submenu(submenu) if submenu.text().ok().as_deref() == Some("File") => {
                Some(submenu)
            }
            _ => None,
        })
        .ok_or_else(|| std::io::Error::other("File menu not found."))?;
    let window_item = menu
        .get(WINDOW_SUBMENU_ID)
        .ok_or_else(|| std::io::Error::other("Window menu not found."))?;
    let window_menu = window_item
        .as_submenu()
        .ok_or_else(|| std::io::Error::other("Window submenu not found."))?;

    // Tauri's default menu assigns the native close-window action in both submenus.
    file.remove_at(0)?;
    file.insert(
        &MenuItem::with_id(app, "close-tab", "Close Tab", true, Some("CmdOrCtrl+W"))?,
        0,
    )?;
    let close_index = window_menu.items()?.len().saturating_sub(1);
    window_menu.remove_at(close_index)?;
    window_menu.insert(
        &MenuItem::with_id(app, "close-window", "Close Window", true, None::<&str>)?,
        close_index,
    )?;

    app.set_menu(menu)?;
    app.on_menu_event(|handle, event| {
        if let Some(window) = handle.get_webview_window("main") {
            match event.id().0.as_str() {
                "close-tab" => {
                    let _ = window.emit("close-active-tab", ());
                }
                "close-window" => {
                    let _ = window.close();
                }
                _ => {}
            }
        }
    });
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED)
                .build(),
        )
        .setup(|app| {
            #[cfg(target_os = "macos")]
            install_tab_menu(app)?;
            let store = Store::open(app.path().app_data_dir()?).map_err(std::io::Error::other)?;
            app.manage(AppState {
                store,
                codex: Codex::default(),
                usage: usage::UsageIndex::default(),
                #[cfg(unix)]
                terminals: terminal::Terminals::default(),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            workspace,
            set_permission_mode,
            add_project,
            create_project_group,
            rename_project_group,
            remove_project_group,
            move_project,
            rename_project,
            archive_project,
            update_chat,
            reveal_project_item,
            open_file_externally,
            open_web_link,
            standalone_folder,
            set_default_account,
            set_project_group_default_account,
            set_project_model_defaults,
            set_project_group_model_defaults,
            list_files,
            move_to_trash,
            read_file,
            create_file,
            read_chat_image,
            save_file,
            git_changes,
            git_diff,
            codex_action,
            usage_report,
            #[cfg(unix)]
            terminal::start_terminal,
            #[cfg(unix)]
            terminal::read_terminal,
            #[cfg(unix)]
            terminal::terminal_exit,
            #[cfg(unix)]
            terminal::write_terminal,
            #[cfg(unix)]
            terminal::resize_terminal,
            #[cfg(unix)]
            terminal::close_terminal,
        ])
        .build(tauri::generate_context!())
        .expect("Failed to start Kraiven")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                let state = app.state::<AppState>();
                #[cfg(unix)]
                state.terminals.shutdown();
                state.codex.shutdown();
            }
        });
}
