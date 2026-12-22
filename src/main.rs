mod chat;
mod inspector;
mod prefs;
mod settings;
mod ui;
mod workbench;
mod workspace;

use gpui::{
    App, AppContext, Bounds, KeyBinding, Menu, MenuItem, QuitMode, TitlebarOptions, WindowBounds,
    WindowOptions, actions, point, px, size,
};
use kraiven_core::AppState;
use std::{path::PathBuf, rc::Rc, sync::Arc};
use workspace::{CloseTab, Workspace};

actions!(
    kraiven,
    [
        About,
        Quit,
        CloseWindow,
        Hide,
        HideOthers,
        Minimize,
        Zoom,
        FullScreen
    ]
);

fn main() {
    gpui::Application::with_platform(Rc::new(gpui_platform_macos::MacPlatform::new(false)))
        .with_assets(ui::Assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(start);
}

fn start(cx: &mut App) {
    cx.set_window_appearance(Some(gpui::WindowAppearance::Dark));
    chat::input::bind_keys(cx);
    workbench::Workbench::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new("cmd-w", CloseTab, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-ctrl-f", FullScreen, None),
    ]);
    cx.on_action(|_: &Quit, cx| request_active_window_close(cx, true));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &Minimize, cx| with_active_window(cx, gpui::Window::minimize_window));
    cx.on_action(|_: &Zoom, cx| with_active_window(cx, gpui::Window::zoom_window));
    cx.on_action(|_: &FullScreen, cx| with_active_window(cx, gpui::Window::toggle_fullscreen));
    #[cfg(target_os = "macos")]
    cx.on_action(|_: &About, _| {
        if let Some(main) = objc2::MainThreadMarker::new() {
            objc2_app_kit::NSApplication::sharedApplication(main)
                .orderFrontStandardAboutPanel(None);
        }
    });
    cx.on_action(|_: &CloseWindow, cx| request_active_window_close(cx, false));
    cx.on_action(|_: &CloseTab, cx| request_active_window_close(cx, false));
    use chat::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
    cx.set_menus([
        Menu {
            name: "Kraiven".into(),
            items: vec![
                MenuItem::action("About Kraiven", About),
                MenuItem::separator(),
                MenuItem::os_submenu("Services", gpui::SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action("Hide Kraiven", Hide),
                MenuItem::action("Hide Others", HideOthers),
                MenuItem::separator(),
                MenuItem::action("Quit Kraiven", Quit),
            ],
            disabled: false,
        },
        Menu {
            name: "File".into(),
            items: vec![MenuItem::action("Close Tab or Window", CloseTab)],
            disabled: false,
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::os_action("Undo", Undo, gpui::OsAction::Undo),
                MenuItem::os_action("Redo", Redo, gpui::OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", Cut, gpui::OsAction::Cut),
                MenuItem::os_action("Copy", Copy, gpui::OsAction::Copy),
                MenuItem::os_action("Paste", Paste, gpui::OsAction::Paste),
                MenuItem::os_action("Select All", SelectAll, gpui::OsAction::SelectAll),
            ],
            disabled: false,
        },
        Menu {
            name: "View".into(),
            items: vec![MenuItem::action("Enter Full Screen", FullScreen)],
            disabled: false,
        },
        Menu {
            name: "Window".into(),
            items: vec![
                MenuItem::action("Minimize", Minimize),
                MenuItem::action("Zoom", Zoom),
                MenuItem::separator(),
                MenuItem::action("Close Window", CloseWindow),
            ],
            disabled: false,
        },
    ]);

    let state = open_workspace();
    let saved_display = state
        .as_ref()
        .ok()
        .and_then(|(_, prefs)| prefs.saved_display());
    let display = saved_display.and_then(|saved| {
        cx.displays()
            .into_iter()
            .find(|display| display.uuid().ok() == Some(saved))
    });
    let display_id = display.as_ref().map(|display| display.id());
    let display = display.or_else(|| cx.primary_display());
    let default = Bounds::centered(display_id, size(px(1330.), px(850.)), cx);
    let bounds = state
        .as_ref()
        .ok()
        .and_then(|(_, prefs)| prefs.window_bounds(primary_scale()))
        .map(|bounds| {
            let Some(display) = &display else {
                return bounds;
            };
            let area = display.visible_bounds();
            let mut restored = bounds.get_bounds();
            if matches!(bounds, WindowBounds::Maximized(_)) {
                // Older versions could store an animation frame that AppKit already treats
                // as zoomed. Start with a smaller frame so the native zoom expands it.
                let max_windowed_size = area.size - size(px(20.), px(20.));
                if restored.size.width >= max_windowed_size.width
                    && restored.size.height >= max_windowed_size.height
                {
                    return WindowBounds::Maximized(Bounds::centered_at(
                        area.center(),
                        default.size.min(&(area.size - size(px(40.), px(40.)))),
                    ));
                }
            }
            // The position is relative to the monitor opening the window.
            if !prefs::usable_bounds(restored, area) {
                restored = Bounds::centered_at(area.center(), restored.size.min(&area.size));
            }
            match bounds {
                WindowBounds::Windowed(_) => WindowBounds::Windowed(restored),
                WindowBounds::Maximized(_) => WindowBounds::Maximized(restored),
                WindowBounds::Fullscreen(_) => WindowBounds::Fullscreen(restored),
            }
        })
        .unwrap_or(WindowBounds::Windowed(default));
    if let Ok((state, _)) = state.as_ref() {
        let state = state.clone();
        cx.on_app_quit(move |cx| {
            for window in cx.windows() {
                let _ = window.update(cx, |_, window, cx| {
                    if let Some(workspace) = window.root::<Workspace>().flatten() {
                        workspace.update(cx, |ui, cx| ui.save_window(window, cx));
                    }
                });
            }
            let state = state.clone();
            async move { state.shutdown() }
        })
        .detach();
    }
    let options = WindowOptions {
        display_id,
        app_id: Some("dev.kraiven.desktop".into()),
        app_owns_titlebar_drag: true,
        titlebar: Some(TitlebarOptions {
            title: None,
            appears_transparent: true,
            traffic_light_position: Some(point(px(16.), px(27.))),
        }),
        window_bounds: Some(bounds),
        window_min_size: Some(size(px(740.), px(530.))),
        ..Default::default()
    };
    use gpui::TaskExt;
    match state {
        Ok((state, prefs)) => cx
            .open_window(options, |window, cx| {
                cx.new(|cx| Workspace::new(state, prefs, window, cx))
            })
            .detach_and_log_err(cx),
        Err(error) => cx
            .open_window(options, |_, cx| cx.new(|_| workspace::StartupError(error)))
            .detach_and_log_err(cx),
    }
    cx.activate(true);
}

fn request_active_window_close(cx: &mut App, quit_if_no_window: bool) {
    cx.defer(move |cx| {
        if let Some(window) = cx
            .active_window()
            .or_else(|| cx.windows().into_iter().next())
        {
            let _ = window.update(cx, |_, window, cx| {
                let close = match window.root::<Workspace>().flatten() {
                    Some(workspace) => workspace.update(cx, |ui, cx| ui.should_close(window, cx)),
                    None => true,
                };
                if close {
                    window.remove_window();
                }
            });
        } else if quit_if_no_window {
            cx.quit();
        }
    });
}

fn with_active_window(cx: &mut App, f: impl FnOnce(&gpui::Window) + 'static) {
    // GPUI returns the window to the app after the action handler finishes.
    cx.defer(move |cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, _| f(window));
        }
    });
}

fn open_workspace() -> Result<(Arc<AppState>, Arc<prefs::Prefs>), String> {
    let custom = std::env::var_os("KRAIVEN_DATA_DIR").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    if custom.is_none() && another_kraiven_is_running() {
        return Err("Quit the other copy of Kraiven, then open this version again.".into());
    }
    let root = custom
        .clone()
        .map(Ok)
        .unwrap_or_else(AppState::default_data_dir)?;
    let legacy = if custom.is_none() {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|home| home.join("Library/WebKit/dev.kraiven.desktop/WebsiteData"))
    } else {
        None
    };
    let state = Arc::new(AppState::open(root.clone())?);
    let prefs = prefs::Prefs::open(&root, legacy.as_deref())
        .map_err(|error| format!("Could not restore workspace preferences. {error}"))?;
    Ok((state, Arc::new(prefs)))
}

#[cfg(target_os = "macos")]
fn primary_scale() -> f32 {
    use core_graphics::display::CGDisplay;
    let display = CGDisplay::main();
    let Some(mode) = display.display_mode() else {
        return 1.;
    };
    if mode.width() == 0 {
        1.
    } else {
        mode.pixel_width() as f32 / mode.width() as f32
    }
}

#[cfg(not(target_os = "macos"))]
fn primary_scale() -> f32 {
    1.
}

#[cfg(target_os = "macos")]
fn another_kraiven_is_running() -> bool {
    use objc2_app_kit::NSRunningApplication;
    use objc2_foundation::NSString;
    let id = NSString::from_str("dev.kraiven.desktop");
    let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&id);
    (0..running.count()).any(|index| {
        let other = running.objectAtIndex(index);
        other.processIdentifier() > 0 && other.processIdentifier() as u32 != std::process::id()
    })
}
