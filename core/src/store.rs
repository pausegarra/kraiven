use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    #[serde(default)]
    pub group_id: Option<String>,
    pub default_account: Option<String>,
    #[serde(default)]
    pub inherit_account: Option<bool>,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
    #[serde(default)]
    pub inherit_model: Option<bool>,
    #[serde(default)]
    pub inherit_effort: Option<bool>,
    #[serde(default)]
    pub archived: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectGroup {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub default_account: Option<String>,
    pub default_model: Option<String>,
    pub default_effort: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub label: String,
    pub email: Option<String>,
    pub user_id: Option<String>,
    pub workspace: Option<String>,
}

#[derive(Clone, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelSettings {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub service_tier: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionMode {
    #[default]
    Ask,
    Auto,
    Full,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub id: String,
    pub project_id: Option<String>,
    pub account_id: String,
    pub title: String,
    #[serde(default)]
    pub archived: bool,
    #[serde(flatten)]
    pub settings: ModelSettings,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Data {
    pub projects: Vec<Project>,
    pub project_groups: Vec<ProjectGroup>,
    pub accounts: Vec<Account>,
    pub chats: Vec<Chat>,
    pub permission_mode: PermissionMode,
}

pub(crate) struct FileLock(pub(crate) File);

impl Drop for FileLock {
    fn drop(&mut self) {
        // A concurrently spawned child can briefly inherit the descriptor
        // before exec. Release the lock even while that copy is open.
        let _ = self.0.unlock();
    }
}

pub struct Store {
    root: PathBuf,
    data: Mutex<Data>,
    _lock: FileLock,
    pub(crate) history_home: PathBuf,
    history_lock: Mutex<()>,
}

impl Store {
    pub fn open(root: PathBuf) -> Result<Self> {
        private_dir(&root)?;
        let root = root.canonicalize().map_err(message)?;
        let lock = lock_workspace(&root)?;
        let data = match fs::read(root.join("workspace.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(message)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Data::default(),
            Err(error) => return Err(message(error)),
        };
        // Custom data directories (including test workspaces) stay self-contained.
        let history_home = if crate::desktop::default_data_dir()
            .and_then(|path| path.canonicalize().map_err(message))
            .is_ok_and(|path| path == root)
        {
            dirs::home_dir()
                .ok_or("Could not locate the Codex home.")?
                .join(".codex")
        } else {
            root.join("codex-history")
        };
        Ok(Self {
            history_home,
            history_lock: Mutex::new(()),
            root,
            data: Mutex::new(data),
            _lock: lock,
        })
    }

    pub fn snapshot(&self) -> Data {
        self.data.lock().unwrap().clone()
    }

    pub fn permission_mode(&self) -> PermissionMode {
        self.data.lock().unwrap().permission_mode
    }

    pub fn set_permission_mode(&self, mode: PermissionMode) -> Result<()> {
        self.update(|data| {
            data.permission_mode = mode;
            Ok(())
        })
    }

    pub fn update<T>(&self, edit: impl FnOnce(&mut Data) -> Result<T>) -> Result<T> {
        let mut current = self.data.lock().unwrap();
        let mut next = current.clone();
        let result = edit(&mut next)?;
        let mut temp = tempfile::NamedTempFile::new_in(&self.root).map_err(message)?;
        serde_json::to_writer_pretty(&mut temp, &next).map_err(message)?;
        temp.as_file().sync_all().map_err(message)?;
        temp.persist(self.root.join("workspace.json"))
            .map_err(message)?;
        *current = next;
        Ok(result)
    }

    pub fn project(&self, id: &str) -> Result<Project> {
        self.data
            .lock()
            .unwrap()
            .projects
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| "Project not found.".into())
    }

    pub fn workspace_dir(&self, project_id: Option<&str>) -> Result<PathBuf> {
        if let Some(id) = project_id {
            return Ok(self.project(id)?.path);
        }
        let folder = self
            .root
            .canonicalize()
            .map_err(message)?
            .join("standalone");
        match fs::symlink_metadata(&folder) {
            Ok(metadata) if !metadata.is_dir() => {
                return Err("The standalone chat folder is not a directory.".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => private_dir(&folder)?,
            Err(error) => return Err(message(error)),
        }
        Ok(folder)
    }

    pub fn account(&self, id: &str) -> Result<Account> {
        self.data
            .lock()
            .unwrap()
            .accounts
            .iter()
            .find(|a| a.id == id)
            .cloned()
            .ok_or_else(|| "Profile not found.".into())
    }

    pub fn chat(&self, id: &str) -> Result<Chat> {
        self.data
            .lock()
            .unwrap()
            .chats
            .iter()
            .find(|c| c.id == id)
            .cloned()
            .ok_or_else(|| "Chat not found.".into())
    }

    pub fn rewind_dir(&self) -> Result<PathBuf> {
        let path = self.root.join("rewind");
        private_dir(&path)?;
        if path.canonicalize().map_err(message)? != path {
            return Err("The checkpoint directory has moved.".into());
        }
        Ok(path)
    }

    pub fn profile_path(&self, id: &str) -> Result<PathBuf> {
        uuid::Uuid::parse_str(id).map_err(message)?;
        Ok(self.root.join("profiles").join(id))
    }

    pub fn profile_dir(&self, id: &str) -> Result<PathBuf> {
        let _guard = self.history_lock.lock().unwrap();
        let dir = self.profile_path(id)?;
        private_dir(dir.parent().unwrap())?;
        private_dir(&dir)?;
        if dir.canonicalize().map_err(message)? != dir {
            return Err("The Codex profile directory has moved.".into());
        }
        crate::history::prepare(&dir, &self.history_home)?;
        let config = dir.join("config.toml");
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(config)
        {
            Ok(mut file) => file
                .write_all(b"cli_auth_credentials_store = \"file\"\n")
                .map_err(message)?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(message(error)),
        }
        Ok(dir)
    }
}

fn lock_workspace(root: &Path) -> Result<FileLock> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(root.join(".kraiven.lock")).map_err(message)?;
    file.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => "Kraiven is already using this workspace.".into(),
        TryLockError::Error(error) => message(error),
    })?;
    Ok(FileLock(file))
}

fn private_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path).map_err(message)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(message)?;
    }
    Ok(())
}

pub fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn full_access_is_saved_as_an_application_preference() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("workspace.json");
        let legacy = json!({
            "chats": [{
                "id": "existing", "accountId": "account", "title": "Existing chat",
                "permissionMode": "full"
            }]
        });
        fs::write(&file, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        assert_eq!(store.permission_mode(), PermissionMode::Ask);
        assert!(store.chat("existing").is_ok());

        store.set_permission_mode(PermissionMode::Full).unwrap();
        assert_eq!(store.permission_mode(), PermissionMode::Full);
        drop(store);
        let reopened = Store::open(directory.path().into()).unwrap();
        assert_eq!(reopened.permission_mode(), PermissionMode::Full);
        assert_eq!(
            serde_json::to_value(reopened.snapshot()).unwrap()["permissionMode"],
            "full"
        );

        reopened.set_permission_mode(PermissionMode::Auto).unwrap();
        drop(reopened);
        let reopened = Store::open(directory.path().into()).unwrap();
        assert_eq!(reopened.permission_mode(), PermissionMode::Auto);
    }

    #[test]
    fn standalone_chats_use_the_application_folder_and_preserve_project_chats() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::open(data.path().into()).unwrap();
        let directory = store.workspace_dir(None).unwrap();
        assert_eq!(
            directory,
            data.path().canonicalize().unwrap().join("standalone")
        );
        assert!(directory.is_dir());

        let mut attached = json!({ "id": "attached", "projectId": "project", "accountId": "account", "title": "Project chat" });
        let chat: Chat = serde_json::from_value(attached.clone()).unwrap();
        assert_eq!(chat.project_id.as_deref(), Some("project"));

        attached["id"] = json!("standalone");
        attached["projectId"] = json!(null);
        let standalone: Chat = serde_json::from_value(attached).unwrap();
        store
            .update(|data| {
                data.chats.extend([chat, standalone]);
                Ok(())
            })
            .unwrap();
        drop(store);
        let saved = Store::open(data.path().into()).unwrap();
        assert_eq!(
            saved.chat("attached").unwrap().project_id.as_deref(),
            Some("project")
        );
        assert!(saved.chat("standalone").unwrap().project_id.is_none());
        assert_eq!(saved.workspace_dir(None).unwrap(), directory);
        assert!(saved.workspace_dir(Some("missing")).is_err());
    }

    #[test]
    fn workspace_lock_is_exclusive_until_the_store_closes() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let inherited = store._lock.0.try_clone().unwrap();
        assert_eq!(
            Store::open(directory.path().into()).err().as_deref(),
            Some("Kraiven is already using this workspace.")
        );
        drop(store);
        assert!(Store::open(directory.path().into()).is_ok());
        drop(inherited);
    }
}
