use crate::{
    ui::*,
    workspace::{Command, MenuEntry},
};
use gpui::{
    AnyElement, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, accesskit::Role, div, prelude::*, px, rgb,
};
use kraiven_core::{
    self as core, AppState,
    files::{Change, Changes, Diff, Entry},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Clone)]
pub enum InspectorEvent {
    Open(String),
    Menu(Point<Pixels>, Vec<MenuEntry>),
    Close,
    NewFile,
}

pub struct Inspector {
    state: Arc<AppState>,
    project: Option<String>,
    standalone: bool,
    name: String,
    path: String,
    show_changes: bool,
    expanded: HashSet<String>,
    tree: HashMap<String, Vec<Entry>>,
    changes: Option<Changes>,
    selected: Option<String>,
    active_path: Option<String>,
    patch: Option<Diff>,
    turn_diff: Option<String>,
    turn_diff_expanded: bool,
    tree_error: Option<String>,
    changes_error: Option<String>,
    patch_error: Option<String>,
    focus: FocusHandle,
    tree_task: Option<gpui::Task<()>>,
    changes_task: Option<gpui::Task<()>>,
    patch_task: Option<gpui::Task<()>>,
}

impl EventEmitter<InspectorEvent> for Inspector {}
impl Focusable for Inspector {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Inspector {
    pub fn new(state: Arc<AppState>, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            project: None,
            standalone: false,
            name: String::new(),
            path: String::new(),
            show_changes: false,
            expanded: HashSet::from([String::new()]),
            tree: HashMap::new(),
            changes: None,
            selected: None,
            active_path: None,
            patch: None,
            turn_diff: None,
            turn_diff_expanded: false,
            tree_error: None,
            changes_error: None,
            patch_error: None,
            focus: cx.focus_handle(),
            tree_task: None,
            changes_task: None,
            patch_task: None,
        }
    }

    pub fn set_active_path(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        if self.active_path != path {
            self.active_path = path;
            cx.notify();
        }
    }

    pub fn turn_diff(&self) -> Option<&str> {
        self.turn_diff.as_deref()
    }

    pub fn set_turn_diff(&mut self, diff: Option<String>, cx: &mut Context<Self>) {
        if diff != self.turn_diff {
            self.turn_diff = diff;
            if self.turn_diff.is_none() {
                self.turn_diff_expanded = false;
            }
            cx.notify();
        }
    }

    pub fn branch(&self) -> Option<&str> {
        self.changes
            .as_ref()
            .and_then(|changes| changes.branch.as_deref())
    }

    pub fn change_count(&self) -> usize {
        self.changes
            .as_ref()
            .map_or(0, |changes| changes.files.len())
    }

    pub fn show_changes(&mut self, cx: &mut Context<Self>) {
        self.show_changes = true;
        cx.notify();
    }

    pub fn set_scope(
        &mut self,
        project: Option<String>,
        standalone: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.project == project && self.standalone == standalone {
            return;
        }
        self.project = project;
        self.standalone = standalone;
        self.tree.clear();
        self.expanded = HashSet::from([String::new()]);
        self.changes = None;
        self.selected = None;
        self.patch = None;
        self.patch_task = None;
        self.tree_task = None;
        self.changes_task = None;
        self.tree_error = None;
        self.changes_error = None;
        self.patch_error = None;
        if let Some(project) = self
            .project
            .as_ref()
            .and_then(|id| self.state.store.project(id).ok())
        {
            self.name = project.name;
            self.path = project.path.to_string_lossy().into_owned();
        } else if self.standalone {
            self.name = "Standalone chats".into();
            self.path = self
                .state
                .store
                .workspace_dir(None)
                .ok()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default();
        } else {
            self.name.clear();
            self.path.clear();
        }
        self.refresh(window, cx);
    }

    pub fn refresh(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.refresh_changes(window, cx);
        self.refresh_tree(window, cx);
        self.refresh_patch(window, cx);
        cx.notify();
    }

    fn has_scope(&self) -> bool {
        self.project.is_some() || self.standalone
    }

    fn refresh_tree(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.has_scope() {
            return;
        }
        let state = self.state.clone();
        let project = self.project.clone();
        let expanded = self.expanded.clone();
        self.tree_task = Some(cx.spawn_in(window, async move |this, cx| {
            let mut tree = HashMap::new();
            let mut error = None;
            let mut unavailable = Vec::new();
            for path in expanded {
                match core::list_files(&state, project.clone(), path.clone()).await {
                    Ok(entries) => {
                        tree.insert(path, entries);
                    }
                    Err(reason) => {
                        if path.is_empty() {
                            error = Some(reason);
                        } else {
                            unavailable.push(path);
                        }
                    }
                }
            }
            let _ = this.update_in(cx, |this, _, cx| {
                this.tree = tree;
                this.tree_error = error;
                this.expanded.retain(|path| !unavailable.contains(path));
                cx.notify();
            });
        }));
    }

    pub fn refresh_changes(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.has_scope() {
            return;
        }
        let state = self.state.clone();
        let project = self.project.clone();
        self.changes_task = Some(cx.spawn_in(window, async move |this, cx| {
            match core::git_changes(&state, project).await {
                Ok(changes) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.changes = Some(changes);
                        this.changes_error = None;
                        this.refresh_patch(window, cx);
                        cx.notify();
                    });
                }
                Err(error) => {
                    let _ = this.update_in(cx, |this, _, cx| {
                        this.changes_error = Some(error);
                        cx.notify();
                    });
                }
            }
        }));
    }

    fn refresh_patch(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(path) = self.selected.clone() else {
            return;
        };
        let state = self.state.clone();
        let project = self.project.clone();
        self.patch_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = core::git_diff(&state, project, path).await;
            let _ = this.update_in(cx, |this, _, cx| {
                match result {
                    Ok(patch) => {
                        this.patch = Some(patch);
                        this.patch_error = None;
                    }
                    Err(error) => {
                        this.patch = None;
                        this.patch_error = Some(error);
                    }
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn toggle(&mut self, path: String, window: &Window, cx: &mut Context<Self>) {
        if !self.expanded.remove(&path) {
            self.expanded.insert(path);
        }
        self.refresh_tree(window, cx);
        cx.notify();
    }

    pub(crate) fn pick_change(&mut self, path: String, window: &Window, cx: &mut Context<Self>) {
        self.patch = None;
        self.patch_error = None;
        self.patch_task = None;
        self.show_changes = true;
        self.selected = (self.selected.as_ref() != Some(&path)).then_some(path);
        self.refresh_patch(window, cx);
        cx.notify();
    }

    fn file_menu(&self, path: &str, directory: bool, deleted: bool) -> Vec<MenuEntry> {
        let mut menu = Vec::new();
        if directory {
            menu.push(MenuEntry {
                title: "New File…",
                icon: "file-plus",
                command: Command::NewFile(path.into()),
            });
            if !path.is_empty() {
                let expanded = self.expanded.contains(path);
                menu.push(MenuEntry {
                    title: if expanded {
                        "Collapse folder"
                    } else {
                        "Expand folder"
                    },
                    icon: if expanded { "folder" } else { "folder-open" },
                    command: Command::ToggleDirectory(path.into()),
                });
            }
        } else if !deleted {
            menu.push(MenuEntry {
                title: "Open in editor",
                icon: "file-code2",
                command: Command::OpenFile(path.into()),
            });
            menu.push(MenuEntry {
                title: "Open with default app",
                icon: "external-link",
                command: Command::External(self.project.clone(), path.into()),
            });
        }
        if self
            .changes
            .as_ref()
            .is_some_and(|changes| changes.files.iter().any(|change| change.path == path))
        {
            menu.push(MenuEntry {
                title: "View changes",
                icon: "git-compare",
                command: Command::InspectDiff(path.into()),
            });
        }
        if !deleted {
            menu.push(MenuEntry {
                title: "Reveal in Finder",
                icon: "folder-open",
                command: Command::Reveal(self.project.clone(), path.into()),
            });
        }
        let (title, value) = if path.is_empty() {
            ("Copy folder path", self.path.clone())
        } else {
            ("Copy relative path", path.into())
        };
        menu.push(MenuEntry {
            title,
            icon: "copy",
            command: Command::Copy(value),
        });
        if path.is_empty() && directory {
            menu.push(MenuEntry {
                title: "Refresh files and changes",
                icon: "refresh-cw",
                command: Command::RefreshFiles,
            });
        }
        if !path.is_empty() && !deleted {
            menu.push(MenuEntry {
                title: "Move to Trash",
                icon: "trash2",
                command: Command::Trash(path.into()),
            });
        }
        menu
    }

    fn with_menu(
        &self,
        row: Stateful<gpui::Div>,
        menu: Vec<MenuEntry>,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let keys = menu.clone();
        row.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                cx.emit(InspectorEvent::Menu(event.position, menu.clone()));
            }),
        )
        .on_key_down(
            cx.listener(move |_, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "f10" && event.keystroke.modifiers.shift {
                    cx.stop_propagation();
                    cx.emit(InspectorEvent::Menu(window.mouse_position(), keys.clone()));
                }
            }),
        )
    }

    fn render_files(&self, cx: &mut Context<Self>) -> AnyElement {
        let root = button(
            "tree-root",
            self.name.clone(),
            labeled_icon("folder-open", self.name.clone(), ACCENT),
        )
        .min_w_0()
        .flex_1()
        .justify_start();
        let toolbar = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(5.))
            .child(self.with_menu(root, self.file_menu("", true, false), cx))
            .child(
                icon_button("root-new-file", "New File", "file-plus", MUTED)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(InspectorEvent::NewFile))),
            );
        div()
            .id("files-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pt(px(6.))
            .px(px(4.))
            .child(toolbar)
            .when_some(self.tree_error.as_ref(), |el, error| {
                el.child(note(error.clone(), ERROR))
            })
            .when(self.tree.get("").is_some_and(Vec::is_empty), |el| {
                el.child(note("This folder is empty.", MUTED))
            })
            .when(
                !self.tree.contains_key("") && self.tree_error.is_none(),
                |el| el.child(note("Opening folder…", MUTED)),
            )
            .children(self.render_tree("", 0, cx))
            .into_any_element()
    }

    fn render_tree(&self, folder: &str, depth: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rendered = Vec::new();
        if let Some(entries) = self.tree.get(folder) {
            for entry in entries {
                let selected = self.active_path.as_deref() == Some(&entry.path);
                let open = entry.directory && self.expanded.contains(&entry.path);
                let path = entry.path.clone();
                let is_dir = entry.directory;
                let image = if is_dir {
                    if open { "folder-open" } else { "folder" }
                } else {
                    "file-code2"
                };
                let content = div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .min_w_0()
                    .child(div().size(px(12.)).when(is_dir, |el| {
                        el.child(icon(
                            if open {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            12.,
                            MUTED,
                        ))
                    }))
                    .child(labeled_icon(image, entry.name.clone(), MUTED));
                let row = button(
                    SharedString::from(format!("entry-{path}")),
                    entry.name.clone(),
                    content,
                )
                .role(Role::TreeItem)
                .w_full()
                .h(px(27.))
                .justify_start()
                .pl(px(10. + depth.min(7) as f32 * 14.))
                .aria_selected(selected)
                .when(selected, |el| el.bg(rgb(SELECTED)).text_color(rgb(ACCENT)))
                .when(is_dir, |el| el.aria_expanded(open))
                .on_click(cx.listener(move |ui, _, window, cx| {
                    if is_dir {
                        ui.toggle(path.clone(), window, cx);
                    } else {
                        cx.emit(InspectorEvent::Open(path.clone()));
                    }
                }));
                rendered.push(
                    self.with_menu(row, self.file_menu(&entry.path, is_dir, false), cx)
                        .into_any_element(),
                );
                if open {
                    rendered.extend(self.render_tree(&entry.path, depth + 1, cx));
                }
            }
        }
        rendered
    }

    fn render_changes(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut body = div()
            .id("changes-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(4.));
        if let Some(error) = &self.changes_error {
            body = body.child(note(error.clone(), ERROR));
        }
        if let Some(changes) = &self.changes {
            if !changes.git {
                body = body.child(note("This folder is outside a Git repository.", MUTED));
            } else if changes.files.is_empty() {
                body = body.child(note("No pending Git changes.", MUTED));
            }
            body = body.children(
                changes
                    .files
                    .iter()
                    .map(|change| self.change_row(change, cx)),
            );
        } else if self.changes_error.is_none() {
            body = body.child(note("Reading changes…", MUTED));
        }
        if let Some(path) = &self.selected {
            let path_for_open = path.clone();
            let can_open = self.changes.as_ref().is_some_and(|c| {
                c.files
                    .iter()
                    .any(|change| change.path == *path && !deleted(change))
            });
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .p(px(6.))
                    .mt(px(7.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .min_w_0()
                            .child(div().truncate().child(path.clone()))
                            .when(can_open, |el| {
                                el.child(
                                    button("patch-open", "Open", "Open")
                                        .text_color(rgb(ACCENT))
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.emit(InspectorEvent::Open(path_for_open.clone()))
                                        })),
                                )
                            }),
                    )
                    .when_some(self.patch_error.as_ref(), |el, error| {
                        el.child(note(error.clone(), ERROR))
                    })
                    .when(self.patch.is_none() && self.patch_error.is_none(), |el| {
                        el.child(note("Loading diff…", MUTED))
                    })
                    .when_some(self.patch.as_ref(), |el, patch| {
                        el.when(!patch.unstaged.is_empty(), |el| {
                            el.child(diff_block("Unstaged", &patch.unstaged))
                        })
                        .when(!patch.staged.is_empty(), |el| {
                            el.child(diff_block("Staged", &patch.staged))
                        })
                        .when(patch.unstaged.is_empty() && patch.staged.is_empty(), |el| {
                            el.child(note("This file no longer has changes.", MUTED))
                        })
                    }),
            );
        }
        if let Some(diff) = &self.turn_diff {
            let title = "Diff from the last task";
            body = body.child(
                div()
                    .mt(px(6.))
                    .p(px(5.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(
                        button(
                            "turn-diff-toggle",
                            title,
                            labeled_icon("git-compare", title, MUTED),
                        )
                        .aria_expanded(self.turn_diff_expanded)
                        .justify_start()
                        .w_full()
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.turn_diff_expanded = !ui.turn_diff_expanded;
                            cx.notify();
                        })),
                    )
                    .when(self.turn_diff_expanded, |el| {
                        el.child(diff_block(title, diff))
                    }),
            );
        }
        body.into_any_element()
    }

    fn change_row(&self, change: &Change, cx: &mut Context<Self>) -> AnyElement {
        let status = format!("{}{}", change.staged, change.unstaged)
            .trim()
            .to_owned();
        let active = Some(&change.path) == self.selected.as_ref();
        let path = change.path.clone();
        let label = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(5.))
            .min_w_0()
            .child(labeled_icon("file-text", path.clone(), MUTED))
            .child(
                div()
                    .flex_none()
                    .font_family(MONO)
                    .text_size(px(11.))
                    .text_color(rgb(if status.contains('D') { ERROR } else { ACCENT }))
                    .child(status),
            );
        let row = button(
            SharedString::from(format!("change-{path}")),
            path.clone(),
            label,
        )
        .h(px(27.))
        .w_full()
        .aria_selected(active)
        .when(active, |el| el.bg(rgb(SELECTED)).text_color(rgb(ACCENT)))
        .on_click(cx.listener(move |ui, _, window, cx| ui.pick_change(path.clone(), window, cx)));
        self.with_menu(
            row,
            self.file_menu(&change.path, false, deleted(change)),
            cx,
        )
        .into_any_element()
    }
}

impl Render for Inspector {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let changes = self.change_count();
        let body = if !self.has_scope() {
            div()
                .p(px(16.))
                .flex()
                .items_start()
                .gap(px(7.))
                .text_color(rgb(MUTED))
                .child(icon("folder", 19., MUTED))
                .child("Open a project or standalone chat to browse files.")
                .into_any_element()
        } else if self.show_changes {
            self.render_changes(cx)
        } else {
            self.render_files(cx)
        };
        let tabs = div()
            .flex_1()
            .flex()
            .items_center()
            .min_w_0()
            .child(
                button("files-tab", "Files", "Files")
                    .h(px(42.))
                    .rounded_none()
                    .when(!self.show_changes, |el| {
                        el.border_b_2()
                            .border_color(rgb(ACCENT))
                            .text_color(rgb(ACCENT))
                    })
                    .on_click(cx.listener(|ui, _, window, cx| {
                        ui.show_changes = false;
                        ui.refresh_tree(window, cx);
                        cx.notify();
                    })),
            )
            .child(
                button(
                    "changes-tab",
                    "Changes",
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child("Changes")
                        .when(changes > 0, |el| {
                            el.child(
                                div()
                                    .font_family(MONO)
                                    .text_size(px(10.))
                                    .px(px(3.))
                                    .rounded(px(4.))
                                    .bg(rgb(0x2b4139))
                                    .text_color(rgb(ACCENT))
                                    .child(changes.to_string()),
                            )
                        }),
                )
                .h(px(42.))
                .rounded_none()
                .when(self.show_changes, |el| {
                    el.border_b_2()
                        .border_color(rgb(ACCENT))
                        .text_color(rgb(ACCENT))
                })
                .on_click(cx.listener(|ui, _, window, cx| {
                    ui.show_changes = true;
                    ui.refresh_changes(window, cx);
                    cx.notify();
                })),
            );
        div()
            .id("inspector")
            .role(Role::Complementary)
            .aria_label("Files and changes")
            .track_focus(&self.focus)
            .tab_group()
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .child(
                div()
                    .h(px(42.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(6.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(tabs)
                    .child(
                        icon_button(
                            "refresh-files",
                            "Refresh files and changes",
                            "refresh-cw",
                            MUTED,
                        )
                        .on_click(cx.listener(|ui, _, window, cx| ui.refresh(window, cx))),
                    )
                    .child(
                        icon_button(
                            "close-files",
                            "Hide file explorer",
                            "panel-right-close",
                            MUTED,
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(InspectorEvent::Close))),
                    ),
            )
            .child(body)
    }
}

fn note(message: impl Into<SharedString>, color: u32) -> gpui::Div {
    div()
        .px(px(9.))
        .py(px(8.))
        .text_color(rgb(color))
        .text_size(px(12.))
        .child(message.into())
}

fn deleted(change: &Change) -> bool {
    change.unstaged == 'D' || (change.staged == 'D' && change.unstaged == ' ')
}

fn diff_block(title: &'static str, text: &str) -> AnyElement {
    let count = text.lines().count();
    let lines: Arc<Vec<SharedString>> = Arc::new(
        text.lines()
            .map(|line| SharedString::from(line.to_string()))
            .collect(),
    );
    let id = SharedString::from(format!("patch-{title}"));
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(div().text_size(px(12.)).text_color(rgb(MUTED)).child(title))
        .child(
            gpui::uniform_list(id, count, move |range, _, _| {
                range
                    .map(|index| {
                        let line = &lines[index];
                        let kind = if line.starts_with("+++") || line.starts_with("---") {
                            0
                        } else if line.starts_with('+') {
                            1
                        } else if line.starts_with('-') {
                            2
                        } else if line.starts_with("@@") {
                            3
                        } else {
                            0
                        };
                        let (background, ink) = match kind {
                            1 => (0x233d32, 0xb6e2ca),
                            2 => (0x442925, 0xf2b6aa),
                            3 => (RAIL, 0xa9c7e4),
                            _ => (RAIL, MUTED),
                        };
                        div()
                            .h(px(17.))
                            .bg(rgb(background))
                            .text_color(rgb(ink))
                            .whitespace_nowrap()
                            .child(if line.is_empty() {
                                SharedString::from(" ")
                            } else {
                                line.clone()
                            })
                    })
                    .collect::<Vec<_>>()
            })
            .h(px((count as f32 * 17.).min(390.).max(17.)))
            .font_family(MONO)
            .text_size(px(11.))
            .bg(rgb(RAIL))
            .px(px(6.)),
        )
        .into_any_element()
}
