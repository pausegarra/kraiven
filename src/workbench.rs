mod editor;
mod quick_commands;
mod terminal;

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};

use gpui::{
    AnyElement, AnyView, App, Context, Entity, Focusable, IntoElement, PromptButton, PromptLevel,
    SharedString, Subscription, Window, div, prelude::*, px, rgb,
};
use kraiven_core::{AppState, files::ReadFile};

use crate::{
    prefs::Prefs,
    ui::{ERROR, LINE, MUTED, icon},
};
use editor::{Editor, EditorEvent};
use quick_commands::{CommandEditor, QuickCommand, SavedCommands};
use terminal::Terminal;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FilePosition {
    pub line: usize,
    pub column: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkTabKind {
    File,
    Terminal,
}

pub struct WorkTab {
    pub id: usize,
    pub title: String,
    pub kind: WorkTabKind,
    pub dirty: bool,
}

pub enum WorkbenchEvent {
    FileSaved(Option<String>),
}

impl gpui::EventEmitter<WorkbenchEvent> for Workbench {}

enum WorkView {
    File {
        path: String,
        editor: Entity<Editor>,
        _subscription: Subscription,
    },
    Terminal {
        terminal: Entity<Terminal>,
        number: usize,
        command: Option<QuickCommand>,
    },
}

struct Tab {
    id: usize,
    title: String,
    view: WorkView,
}

struct FileNotice {
    path: String,
    message: String,
    can_open_externally: bool,
}

#[derive(Default)]
struct WorkspaceViews {
    tabs: Vec<Tab>,
    active: Option<usize>,
    requested_open: Option<usize>,
    notice: Option<FileNotice>,
}

pub struct Workbench {
    state: Arc<AppState>,
    prefs: Arc<Prefs>,
    active_scope: Option<String>,
    views: HashMap<Option<String>, WorkspaceViews>,
    pending: HashMap<(Option<String>, String), (usize, Option<FilePosition>)>,
    closing: HashSet<usize>,
    next_id: usize,
    commands: SavedCommands,
    command_trigger: Option<gpui::FocusHandle>,
    command_menu_focus: Option<gpui::FocusHandle>,
    command_menu: Option<String>,
    command_editor: Option<CommandEditor>,
    command_error: Option<String>,
}

impl Workbench {
    pub fn new(state: Arc<AppState>, prefs: Arc<Prefs>) -> Self {
        let commands = prefs
            .get(quick_commands::PREF_KEY)
            .and_then(|value| serde_json::from_str(&value).ok())
            .unwrap_or_default();
        Self {
            state,
            prefs,
            active_scope: None,
            views: HashMap::new(),
            pending: HashMap::new(),
            closing: HashSet::new(),
            next_id: 0,
            commands,
            command_trigger: None,
            command_menu_focus: None,
            command_menu: None,
            command_editor: None,
            command_error: None,
        }
    }

    pub fn bind_keys(cx: &mut App) {
        editor::bind_keys(cx);
        terminal::bind_keys(cx);
    }

    fn allocate_id(&mut self) -> usize {
        self.next_id += 1;
        self.next_id
    }

    fn scope(&self, scope: Option<&str>) -> Option<&WorkspaceViews> {
        self.views.get(&scope.map(str::to_owned))
    }

    pub fn tabs(&self, scope: Option<&str>, cx: &App) -> Vec<WorkTab> {
        self.scope(scope)
            .into_iter()
            .flat_map(|workspace| &workspace.tabs)
            .map(|tab| {
                let (kind, dirty) = match &tab.view {
                    WorkView::File { editor, .. } => (WorkTabKind::File, editor.read(cx).dirty(cx)),
                    WorkView::Terminal { .. } => (WorkTabKind::Terminal, false),
                };
                WorkTab {
                    id: tab.id,
                    title: tab.title.clone(),
                    kind,
                    dirty,
                }
            })
            .collect()
    }

    pub fn active_tab(&self, scope: Option<&str>) -> Option<usize> {
        self.scope(scope)?.active
    }

    pub fn active_path(&self, scope: Option<&str>) -> Option<&str> {
        let workspace = self.scope(scope)?;
        let tab = workspace
            .tabs
            .iter()
            .find(|tab| Some(tab.id) == workspace.active)?;
        match &tab.view {
            WorkView::File { path, .. } => Some(path),
            WorkView::Terminal { .. } => None,
        }
    }

    pub fn view(&self, scope: Option<&str>) -> Option<AnyView> {
        let workspace = self.scope(scope)?;
        let tab = workspace
            .tabs
            .iter()
            .find(|tab| Some(tab.id) == workspace.active)?;
        Some(match &tab.view {
            WorkView::File { editor, .. } => editor.clone().into(),
            WorkView::Terminal { terminal, .. } => terminal.clone().into(),
        })
    }

    pub fn activate_tab(
        &mut self,
        scope: Option<String>,
        id: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_scope != scope {
            if let Some(previous) = self.views.get_mut(&self.active_scope) {
                previous.requested_open = None;
            }
            self.command_menu = None;
            self.active_scope = scope.clone();
        }
        let workspace = self.views.entry(scope).or_default();
        workspace.requested_open = None;
        if let Some(id) = id {
            let Some(tab) = workspace.tabs.iter().find(|tab| tab.id == id) else {
                return;
            };
            match &tab.view {
                WorkView::File { editor, .. } => editor.read(cx).focus_handle(cx).focus(window, cx),
                WorkView::Terminal { terminal, .. } => {
                    terminal.read(cx).focus_handle(cx).focus(window, cx)
                }
            }
        }
        workspace.active = id;
        cx.notify();
    }

    pub fn open_file(
        &mut self,
        scope: Option<String>,
        path: String,
        position: Option<FilePosition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_scope != scope {
            self.activate_tab(scope.clone(), None, window, cx);
        }
        let path = path.trim_start_matches("./").to_owned();
        let workspace = self.views.entry(scope.clone()).or_default();
        workspace.notice = None;
        let path = if Path::new(&path).is_absolute() {
            let relative = self
                .state
                .store
                .workspace_dir(scope.as_deref())
                .ok()
                .and_then(|root| Path::new(&path).strip_prefix(root).ok())
                .and_then(Path::to_str)
                .filter(|path| {
                    !path.is_empty()
                        && Path::new(path)
                            .components()
                            .all(|part| matches!(part, std::path::Component::Normal(_)))
                })
                .map(str::to_owned);
            let Some(relative) = relative else {
                workspace.notice = Some(FileNotice {
                    path,
                    message: "This file is outside the current workspace.".into(),
                    can_open_externally: true,
                });
                cx.notify();
                return;
            };
            relative
        } else {
            path
        };
        if let Some((id, editor)) = workspace.tabs.iter().find_map(|tab| match &tab.view {
            WorkView::File {
                path: open_path,
                editor,
                ..
            } if open_path == &path => Some((tab.id, editor.clone())),
            _ => None,
        }) {
            if let Some(position) = position {
                editor.update(cx, |editor, cx| editor.go_to(position, cx));
            }
            self.activate_tab(scope, Some(id), window, cx);
            return;
        }
        let key = (scope.clone(), path.clone());
        if let Some((id, target)) = self.pending.get_mut(&key) {
            *target = position;
            workspace.requested_open = Some(*id);
            return;
        }
        let id = self.allocate_id();
        self.views.entry(scope.clone()).or_default().requested_open = Some(id);
        self.pending.insert(key.clone(), (id, position));
        let state = self.state.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = kraiven_core::read_file(&state, scope.clone(), path.clone()).await;
            this.update_in(cx, |this, window, cx| {
                let Some((_, position)) = this.pending.remove(&key) else {
                    return;
                };
                let workspace = this.views.entry(scope.clone()).or_default();
                let activate = workspace.requested_open == Some(id) && this.active_scope == scope;
                if activate {
                    workspace.requested_open = None;
                }
                match result {
                    Ok(ReadFile::Text { content }) => {
                        let editor = cx.new(|cx| {
                            Editor::new(state, scope.clone(), path.clone(), content, position, cx)
                        });
                        let saved_scope = scope.clone();
                        let subscription = cx.subscribe(&editor, move |_this, _, event, cx| {
                            if matches!(event, EditorEvent::Saved) {
                                cx.emit(WorkbenchEvent::FileSaved(saved_scope.clone()));
                            }
                            cx.notify();
                        });
                        let title = path.rsplit('/').next().unwrap_or(&path).to_owned();
                        workspace.tabs.push(Tab {
                            id,
                            title,
                            view: WorkView::File {
                                path,
                                editor,
                                _subscription: subscription,
                            },
                        });
                        if activate {
                            this.activate_tab(scope, Some(id), window, cx);
                        }
                    }
                    Ok(ReadFile::Unsupported { message }) => {
                        workspace.notice = Some(FileNotice {
                            path,
                            message: message.to_string(),
                            can_open_externally: true,
                        });
                    }
                    Err(message) => {
                        workspace.notice = Some(FileNotice {
                            path,
                            message,
                            can_open_externally: false,
                        });
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn notice(&self, scope: Option<&str>, cx: &Context<Self>) -> Option<AnyElement> {
        let notice = self
            .scope(scope)
            .and_then(|workspace| workspace.notice.as_ref());
        let (message, path, external) = match notice {
            Some(notice) => (
                notice.message.clone(),
                Some(notice.path.clone()),
                notice.can_open_externally,
            ),
            None => (self.command_error.clone()?, None, false),
        };
        let scope = scope.map(str::to_owned);
        let dismiss_scope = scope.clone();
        let mut row = div()
            .flex()
            .items_center()
            .gap_2()
            .px(px(12.))
            .py(px(6.))
            .border_b_1()
            .border_color(rgb(LINE))
            .text_color(rgb(ERROR))
            .child(div().flex_1().child(message));
        if let Some(path) = path {
            row = row.child(div().text_color(rgb(MUTED)).child(path.clone()));
            if external {
                row = row.child(
                    work_button("external-file", "Open with default app")
                        .child("Open with default app")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let state = this.state.clone();
                            let path = path.clone();
                            let scope = scope.clone();
                            cx.spawn_in(window, async move |this, cx| {
                                let result = kraiven_core::open_file_externally(
                                    &state,
                                    scope.clone(),
                                    path.clone(),
                                )
                                .await;
                                this.update(cx, |this, cx| {
                                    let workspace = this.views.entry(scope).or_default();
                                    if workspace
                                        .notice
                                        .as_ref()
                                        .is_some_and(|notice| notice.path == path)
                                    {
                                        match result {
                                            Ok(()) => workspace.notice = None,
                                            Err(message) => {
                                                workspace.notice = Some(FileNotice {
                                                    path,
                                                    message,
                                                    can_open_externally: true,
                                                })
                                            }
                                        }
                                        cx.notify();
                                    }
                                })
                                .ok();
                            })
                            .detach();
                        })),
                );
            }
        }
        Some(
            row.child(
                work_button("dismiss-workbench-notice", "Dismiss notice")
                    .child(icon("x", 15., MUTED))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(workspace) = this.views.get_mut(&dismiss_scope) {
                            workspace.notice = None;
                        }
                        this.command_error = None;
                        cx.notify();
                    })),
            )
            .into_any_element(),
        )
    }

    pub fn close_tab(
        &mut self,
        scope: Option<String>,
        id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing.contains(&id) {
            return;
        }
        let Some(tab) = self
            .scope(scope.as_deref())
            .and_then(|workspace| workspace.tabs.iter().find(|tab| tab.id == id))
        else {
            return;
        };
        let question = match &tab.view {
            WorkView::File { editor, .. } => {
                let editor = editor.read(cx);
                if editor.busy() {
                    return;
                }
                editor.dirty(cx).then(|| {
                    (
                        "Unsaved changes",
                        "Discard your changes and close this file?".to_owned(),
                        "Discard and Close",
                    )
                })
            }
            WorkView::Terminal {
                terminal, command, ..
            } => command
                .as_ref()
                .filter(|_| terminal.read(cx).is_running())
                .map(|command| {
                    (
                        "Close terminal",
                        format!("Stop “{}” and close its terminal?", command.name),
                        "Stop and close",
                    )
                }),
        };
        if let Some((title, detail, action)) = question {
            self.closing.insert(id);
            let prompt = window.prompt(
                PromptLevel::Warning,
                title,
                Some(&detail),
                &[PromptButton::ok(action), PromptButton::cancel("Cancel")],
                cx,
            );
            cx.spawn_in(window, async move |this, cx| {
                let confirmed = prompt.await == Ok(0);
                this.update_in(cx, |this, window, cx| {
                    this.closing.remove(&id);
                    if confirmed {
                        this.remove_tab(scope, id, window, cx);
                    }
                })
                .ok();
            })
            .detach();
        } else {
            self.remove_tab(scope, id, window, cx);
        }
    }

    fn remove_tab(
        &mut self,
        scope: Option<String>,
        id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.views.get_mut(&scope) else {
            return;
        };
        let Some(index) = workspace.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let tab = workspace.tabs.remove(index);
        if let WorkView::Terminal { terminal, .. } = tab.view {
            terminal.update(cx, |terminal, cx| terminal.close(cx));
        }
        if workspace.active == Some(id) {
            let next = workspace.tabs.last().map(|tab| tab.id);
            if self.active_scope == scope {
                self.activate_tab(scope, next, window, cx);
            } else {
                workspace.active = next;
            }
        }
        cx.notify();
    }

    pub fn is_dirty_under(&self, scope: Option<&str>, path: &str, cx: &App) -> bool {
        self.scope(scope).is_some_and(|workspace| {
            workspace.tabs.iter().any(|tab| match &tab.view {
                WorkView::File {
                    path: candidate,
                    editor,
                    ..
                } => affected(candidate, path) && editor.read(cx).dirty(cx),
                _ => false,
            })
        })
    }

    pub fn is_busy_under(&self, scope: Option<&str>, path: &str, cx: &App) -> bool {
        self.pending
            .keys()
            .any(|(project, candidate)| project.as_deref() == scope && affected(candidate, path))
            || self.scope(scope).is_some_and(|workspace| {
                workspace.tabs.iter().any(|tab| match &tab.view {
                    WorkView::File {
                        path: candidate,
                        editor,
                        ..
                    } => affected(candidate, path) && editor.read(cx).busy(),
                    _ => false,
                })
            })
    }

    pub fn remove_under(&mut self, scope: Option<&str>, path: &str, cx: &mut Context<Self>) {
        let scope = scope.map(str::to_owned);
        self.pending
            .retain(|(project, candidate), _| *project != scope || !affected(candidate, path));
        if let Some(workspace) = self.views.get_mut(&scope) {
            workspace.tabs.retain(|tab| match &tab.view {
                WorkView::File {
                    path: candidate, ..
                } => !affected(candidate, path),
                _ => true,
            });
            if !workspace
                .tabs
                .iter()
                .any(|tab| Some(tab.id) == workspace.active)
            {
                workspace.active = None;
            }
            if workspace
                .notice
                .as_ref()
                .is_some_and(|notice| affected(&notice.path, path))
            {
                workspace.notice = None;
            }
            cx.notify();
        }
    }

    pub fn close_project(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let scope = Some(project_id.to_owned());
        self.pending.retain(|(project, _), _| *project != scope);
        if let Some(workspace) = self.views.remove(&scope) {
            for tab in workspace.tabs {
                if let WorkView::Terminal { terminal, .. } = tab.view {
                    terminal.update(cx, |terminal, cx| terminal.close(cx));
                }
            }
            cx.notify();
        }
    }

    pub fn new_terminal(
        &mut self,
        project_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_terminal(project_id, None, window, cx);
    }

    fn open_terminal(
        &mut self,
        project_id: String,
        command: Option<QuickCommand>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = Some(project_id.clone());
        if let Some(command) = &command
            && let Some(id) = self.scope(Some(&project_id)).and_then(|workspace| {
                workspace.tabs.iter().find_map(|tab| match &tab.view {
                    WorkView::Terminal {
                        terminal,
                        command: Some(running),
                        ..
                    } if running.id == command.id && terminal.read(cx).is_running() => Some(tab.id),
                    _ => None,
                })
            })
        {
            self.activate_tab(scope, Some(id), window, cx);
            return;
        }
        let id = self.allocate_id();
        let workspace = self.views.entry(scope.clone()).or_default();
        let number = if command.is_some() {
            0
        } else {
            workspace
                .tabs
                .iter()
                .filter_map(|tab| match tab.view {
                    WorkView::Terminal { number, .. } => Some(number),
                    _ => None,
                })
                .max()
                .unwrap_or(0)
                + 1
        };
        let title = command
            .as_ref()
            .map(|command| command.name.clone())
            .unwrap_or_else(|| {
                if number == 1 {
                    "Terminal".into()
                } else {
                    format!("Terminal {number}")
                }
            });
        let terminal = cx.new(|cx| {
            Terminal::new(
                self.state.clone(),
                project_id,
                title.clone(),
                command.as_ref().map(|command| command.run()),
                cx,
            )
        });
        workspace.tabs.push(Tab {
            id,
            title,
            view: WorkView::Terminal {
                terminal,
                command,
                number,
            },
        });
        self.activate_tab(scope, Some(id), window, cx);
    }
}

fn affected(candidate: &str, path: &str) -> bool {
    candidate == path
        || candidate
            .strip_prefix(path)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn work_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .focusable()
        .tab_stop(true)
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .min_h(px(27.))
        .px(px(6.))
        .rounded(px(5.))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(crate::ui::HOVER)))
        .focus_visible(|style| style.border_1().border_color(rgb(crate::ui::ACCENT)))
}
