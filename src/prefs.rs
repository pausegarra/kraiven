use gpui::{Bounds, Pixels, WindowBounds, point, px, size};
use rusqlite::{Connection, OpenFlags, types::ValueRef};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

const WINDOW: &str = "window-bounds";

pub struct Prefs {
    path: PathBuf,
    values: Mutex<BTreeMap<String, String>>,
}

impl Prefs {
    pub fn open(root: &Path, legacy_webkit: Option<&Path>) -> anyhow::Result<Self> {
        let path = root.join("gpui-preferences.json");
        let (values, imported) = match fs::read(&path) {
            Ok(bytes) => (serde_json::from_slice(&bytes)?, false),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let mut values = match legacy_webkit {
                    Some(directory) => load_legacy(directory)?,
                    None => BTreeMap::new(),
                };
                match fs::read(root.join(".window-state.json")) {
                    Ok(bytes) => {
                        let windows: BTreeMap<String, SavedWindow> =
                            serde_json::from_slice(&bytes)?;
                        if let Some(window) = windows.get("main") {
                            values.insert(WINDOW.into(), serde_json::to_string(window)?);
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
                (values, true)
            }
            Err(error) => return Err(error.into()),
        };
        let prefs = Self {
            path,
            values: Mutex::new(values),
        };
        if imported {
            prefs.persist(&prefs.values.lock().unwrap())?;
        }
        Ok(prefs)
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.values.lock().unwrap().get(key).cloned()
    }

    pub fn set(&self, key: &str, value: String) -> Result<(), String> {
        let mut current = self.values.lock().unwrap();
        if current.get(key) == Some(&value) {
            return Ok(());
        }
        let mut next = current.clone();
        next.insert(key.into(), value);
        self.persist(&next).map_err(|error| error.to_string())?;
        *current = next;
        Ok(())
    }

    fn persist(&self, values: &BTreeMap<String, String>) -> anyhow::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
        serde_json::to_writer(&mut file, values)?;
        file.as_file().sync_all()?;
        file.persist(&self.path)?;
        Ok(())
    }

    pub fn window_bounds(&self, scale: f32) -> Option<WindowBounds> {
        let saved: SavedWindow = serde_json::from_str(&self.get(WINDOW)?).ok()?;
        let scale = if saved.logical { 1. } else { scale };
        let bounds = Bounds::new(
            point(px(saved.x / scale), px(saved.y / scale)),
            size(
                px((saved.width / scale).max(740.)),
                px((saved.height / scale).max(530.)),
            ),
        );
        Some(if saved.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        })
    }

    pub fn saved_display(&self) -> Option<uuid::Uuid> {
        let saved: SavedWindow = serde_json::from_str(&self.get(WINDOW)?).ok()?;
        saved.display
    }

    pub fn save_window(
        &self,
        bounds: WindowBounds,
        display: Option<uuid::Uuid>,
    ) -> Result<(), String> {
        let maximized = matches!(bounds, WindowBounds::Maximized(_));
        let bounds = match bounds {
            WindowBounds::Windowed(bounds) | WindowBounds::Maximized(bounds) => bounds,
            WindowBounds::Fullscreen(_) => return Ok(()),
        };
        let Bounds { origin, size } = bounds;
        let saved = SavedWindow {
            x: f32::from(origin.x),
            y: f32::from(origin.y),
            width: f32::from(size.width),
            height: f32::from(size.height),
            logical: true,
            maximized,
            display,
        };
        self.set(
            WINDOW,
            serde_json::to_string(&saved).map_err(|error| error.to_string())?,
        )
    }
}

#[derive(Deserialize, Serialize)]
struct SavedWindow {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    maximized: bool,
    #[serde(default)]
    display: Option<uuid::Uuid>,
    #[serde(default)]
    logical: bool,
}

pub fn usable_bounds(saved: WindowBounds, screens: impl Iterator<Item = Bounds<Pixels>>) -> bool {
    let bounds = match saved {
        WindowBounds::Windowed(bounds)
        | WindowBounds::Maximized(bounds)
        | WindowBounds::Fullscreen(bounds) => bounds,
    };
    screens.into_iter().any(|screen| {
        let x = bounds.origin.x.max(screen.origin.x);
        let y = bounds.origin.y.max(screen.origin.y);
        let right = (bounds.origin.x + bounds.size.width).min(screen.origin.x + screen.size.width);
        let bottom =
            (bounds.origin.y + bounds.size.height).min(screen.origin.y + screen.size.height);
        right - x > px(100.) && bottom - y > px(70.)
    })
}

fn load_legacy(website_data: &Path) -> anyhow::Result<BTreeMap<String, String>> {
    let mut values = BTreeMap::new();
    let old = website_data.join("LocalStorage/tauri_localhost_0.localstorage");
    if old.try_exists()? {
        read_storage(&old, &mut values)?;
    }
    let profiles = match fs::read_dir(website_data.join("Default")) {
        Ok(profiles) => profiles,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(values),
        Err(error) => return Err(error.into()),
    };
    for profile in profiles {
        let profile = profile?;
        if !profile.file_type()?.is_dir() {
            continue;
        }
        for origin in fs::read_dir(profile.path())? {
            let origin = origin?;
            if !origin.file_type()?.is_dir() {
                continue;
            }
            let db = origin.path().join("LocalStorage/localstorage.sqlite3");
            if !db.try_exists()? {
                continue;
            }
            let identifier = fs::read(origin.path().join("origin"))?;
            // WebKit serializes the top and client origins as protocol and host strings.
            if identifier.windows(5).any(|word| word == b"tauri")
                && identifier.windows(9).any(|word| word == b"localhost")
            {
                read_storage(&db, &mut values)?;
            }
        }
    }
    Ok(values)
}

fn read_storage(path: &Path, values: &mut BTreeMap<String, String>) -> anyhow::Result<()> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut statement =
        db.prepare("SELECT key, value FROM ItemTable WHERE key LIKE 'kraiven-%'")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let key: String = row.get(0)?;
        if !matches!(
            key.as_str(),
            "kraiven-quick-commands"
                | "kraiven-unread-chats"
                | "kraiven-project"
                | "kraiven-standalone-expanded"
                | "kraiven-collapsed-project-folders"
                | "kraiven-projects-width"
                | "kraiven-inspector-width"
        ) && !key.starts_with("kraiven-context:")
        {
            continue;
        }
        let value = match row.get_ref(1)? {
            ValueRef::Text(text) => String::from_utf8(text.to_owned())?,
            ValueRef::Blob(bytes) if bytes.len() % 2 == 0 => {
                let units: Vec<_> = bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                String::from_utf16(&units)?
            }
            _ => anyhow::bail!("Could not read the previous value for {key}."),
        };
        values.insert(key, value);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_zoom_and_monitor_with_logical_geometry() {
        let directory = tempfile::tempdir().unwrap();
        let display = uuid::Uuid::new_v4();
        let bounds = WindowBounds::Maximized(Bounds::new(
            point(px(30.), px(41.)),
            size(px(1200.), px(750.)),
        ));
        let prefs = Prefs::open(directory.path(), None).unwrap();
        prefs.save_window(bounds, Some(display)).unwrap();
        let reopened = Prefs::open(directory.path(), None).unwrap();
        assert_eq!(reopened.saved_display(), Some(display));
        assert_eq!(reopened.window_bounds(2.), Some(bounds));
    }

    #[test]
    fn imports_once_and_preserves_later_preferences() {
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path().join("app");
        let webkit = directory.path().join("WebKit");
        let origin = webkit.join("Default/top/client");
        let storage = origin.join("LocalStorage");
        fs::create_dir_all(&storage).unwrap();
        fs::create_dir(&data).unwrap();
        fs::write(origin.join("origin"), b"\x05tauri\x09localhost").unwrap();
        let db_path = storage.join("localstorage.sqlite3");
        let db = Connection::open(&db_path).unwrap();
        db.execute("CREATE TABLE ItemTable (key TEXT, value BLOB)", [])
            .unwrap();
        let value: Vec<_> = "á🍃".encode_utf16().flat_map(u16::to_le_bytes).collect();
        db.execute(
            "INSERT INTO ItemTable VALUES (?1, ?2)",
            rusqlite::params!["kraiven-project", value],
        )
        .unwrap();
        db.execute(
            "INSERT INTO ItemTable VALUES ('kraiven-ignored', 'not copied')",
            [],
        )
        .unwrap();
        drop(db);
        let first = Prefs::open(&data, Some(&webkit)).unwrap();
        assert_eq!(first.get("kraiven-project").as_deref(), Some("á🍃"));
        assert_eq!(first.get("kraiven-ignored"), None);
        first.set("kraiven-project", "new value".into()).unwrap();
        let second = Prefs::open(&data, Some(&webkit)).unwrap();
        assert_eq!(second.get("kraiven-project").as_deref(), Some("new value"));
        assert!(db_path.exists());
    }
}
