use crate::{
    chat::{
        ChatActivity, Conversation, ConversationEvent,
        input::{InputEvent, InputMode, TextInput},
    },
    inspector::Inspector,
    prefs::Prefs,
    ui::*,
    workbench::{FilePosition, WorkTabKind, Workbench},
};
use gpui::{
    AnyElement, AppContext, Bounds, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, PathPromptOptions, Pixels, Point,
    PromptLevel, Render, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
    WindowBounds, accesskit::Role, actions, div, prelude::*, px, rgb,
};
use kraiven_core::{
    self as core, AppState,
    store::{Chat, Data, Project, ProjectGroup},
};
use std::{collections::HashSet, future::Future, sync::Arc, time::Duration};

actions!(workspace, [CloseTab]);

#[derive(Clone, PartialEq, Eq)]
pub enum Screen {
    Accounts,
    Usage,
    Project(String),
    Group(Option<String>),
    Archives(Option<String>),
}

#[derive(Clone)]
enum Edit {
    RenameChat(String),
    CreateFile(String),
}

#[derive(Clone)]
pub enum Command {
    NewProject(Option<String>),
    NewProjectChat(String),
    NewStandaloneChat,
    NewTerminal(String),
    RemoveProject(String),
    Open(Screen),
    RenameChat(String, String),
    ArchiveChat(String, bool),
    Reveal(Option<String>, String),
    External(Option<String>, String),
    NewFile(String),
    OpenFile(String),
    OpenChat(Option<String>, String),
    InspectDiff(String),
    ToggleDirectory(String),
    RefreshFiles,
    Trash(String),
    Copy(String),
}

#[derive(Clone)]
pub struct MenuEntry {
    pub title: &'static str,
    pub icon: &'static str,
    pub command: Command,
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Projects,
    Inspector,
}

struct Drag {
    side: Side,
    x: Pixels,
    width: f32,
}

struct MenuState {
    position: Point<Pixels>,
    entries: Vec<MenuEntry>,
    focus: Vec<FocusHandle>,
}

pub struct Workspace {
    pub(crate) state: Arc<AppState>,
    prefs: Arc<Prefs>,
    pub(crate) data: Data,
    project: Option<String>,
    standalone: bool,
    chat: Option<String>,
    project_page: usize,
    standalone_page: usize,
    collapsed: HashSet<String>,
    standalone_expanded: bool,
    show_projects: bool,
    show_inspector: bool,
    projects_width: Option<f32>,
    inspector_width: Option<f32>,
    drag: Option<Drag>,
    pub(crate) screen: Vec<Screen>,
    pub(crate) error: Option<String>,
    menu: Option<MenuState>,
    edit: Option<Edit>,
    edit_input: Entity<TextInput>,
    focus: FocusHandle,
    projects_focus: FocusHandle,
    inspector_focus: FocusHandle,
    project_panel_focus: FocusHandle,
    context_focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    overlay_focus: Option<FocusHandle>,
    last_width: f32,
    settled_windowed_bounds: Bounds<Pixels>,
    window_save: Option<gpui::Task<()>>,
    confirm_close: bool,
    pub(crate) conversation: Entity<Conversation>,
    workbench: Entity<Workbench>,
    pub(crate) inspector: Entity<Inspector>,
    pub(crate) settings: crate::settings::Settings,
}

impl Workspace {
    pub fn new(
        state: Arc<AppState>,
        prefs: Arc<Prefs>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let data = state.store.snapshot();
        let remembered = prefs.get("kraiven-project");
        let standalone = remembered.as_deref() == Some("standalone");
        let project = if standalone {
            None
        } else {
            remembered
                .as_ref()
                .and_then(|id| data.projects.iter().find(|p| &p.id == id && !p.archived))
                .or_else(|| data.projects.iter().find(|p| !p.archived))
                .map(|p| p.id.clone())
        };
        let width = f32::from(window.viewport_size().width);
        let conversation = cx.new(|cx| Conversation::new(state.clone(), prefs.clone(), cx));
        let workbench = cx.new(|_| Workbench::new(state.clone(), prefs.clone()));
        let inspector = cx.new(|cx| Inspector::new(state.clone(), cx));
        let edit_input = cx.new(|cx| TextInput::new(InputMode::SingleLine, "", cx));
        let settings = crate::settings::Settings::new(cx);
        cx.subscribe_in(&conversation, window, Self::conversation_event)
            .detach();
        cx.subscribe_in(&inspector, window, Self::inspector_event)
            .detach();
        cx.observe(&conversation, |ui, conversation, cx| {
            let diff = conversation.read(cx).last_diff();
            if ui.inspector.read(cx).turn_diff() != diff {
                let diff = diff.map(str::to_owned);
                ui.inspector
                    .update(cx, |view, cx| view.set_turn_diff(diff, cx));
            }
        })
        .detach();
        cx.observe(&workbench, |ui, workbench, cx| {
            let path = workbench
                .read(cx)
                .active_path(ui.project.as_deref())
                .map(str::to_owned);
            ui.inspector
                .update(cx, |view, cx| view.set_active_path(path, cx));
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&workbench, window, |ui, _, event, window, cx| {
            let crate::workbench::WorkbenchEvent::FileSaved(scope) = event;
            if *scope == ui.project {
                ui.inspector
                    .update(cx, |view, cx| view.refresh_changes(window, cx));
            }
        })
        .detach();
        cx.observe(&inspector, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(
            &edit_input,
            window,
            |ui, _, event, window, cx| match event {
                InputEvent::Submit => ui.submit_edit(window, cx),
                InputEvent::Dismiss => ui.close_edit(window, cx),
                _ => {}
            },
        )
        .detach();
        cx.observe_window_bounds(window, Self::window_bounds_changed)
            .detach();
        let root = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            root.update(cx, |ui, cx| ui.should_close(window, cx))
                .unwrap_or(true)
        });
        let mut this = Self {
            collapsed: prefs
                .get("kraiven-collapsed-project-folders")
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default(),
            standalone_expanded: prefs.get("kraiven-standalone-expanded").as_deref()
                != Some("false"),
            projects_width: read_width(&prefs, Side::Projects),
            inspector_width: read_width(&prefs, Side::Inspector),
            show_projects: width > 820.,
            show_inspector: width > 1000.,
            last_width: width,
            state,
            prefs: prefs.clone(),
            data,
            project,
            standalone,
            chat: None,
            project_page: 0,
            standalone_page: 0,
            drag: None,
            screen: Vec::new(),
            error: None,
            menu: None,
            edit: None,
            edit_input,
            focus: cx.focus_handle(),
            projects_focus: cx.focus_handle().tab_stop(true),
            inspector_focus: cx.focus_handle().tab_stop(true),
            project_panel_focus: cx.focus_handle(),
            context_focus: cx.focus_handle(),
            return_focus: None,
            overlay_focus: None,
            settled_windowed_bounds: window.window_bounds().get_bounds(),
            window_save: None,
            confirm_close: false,
            conversation,
            workbench,
            inspector,
            settings,
        };
        this.init_settings(window, cx);
        this.sync_scope(window, cx);
        window.focus(&this.focus, cx);
        this
    }

    pub(crate) fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let workbench = self.workbench.read(cx);
        let dirty = self
            .data
            .projects
            .iter()
            .map(|project| Some(project.id.as_str()))
            .chain(std::iter::once(None))
            .any(|scope| workbench.tabs(scope, cx).iter().any(|tab| tab.dirty));
        if !dirty {
            self.save_window(window, cx);
            return true;
        }
        if self.confirm_close {
            return false;
        }
        self.confirm_close = true;
        let reply = window.prompt(
            PromptLevel::Warning,
            "Unsaved changes",
            Some("Some files have unsaved changes. Close Kraiven?"),
            &["Cancel", "Close Without Saving"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let accepted = reply.await.ok() == Some(1);
            let _ = this.update_in(cx, |this, window, cx| {
                this.confirm_close = false;
                if accepted {
                    this.save_window(window, cx);
                    window.remove_window();
                }
            });
        })
        .detach();
        false
    }

    pub(crate) fn save_window(&mut self, window: &Window, cx: &gpui::App) {
        let display = window.display(cx);
        let bounds = match window.window_bounds() {
            // GPUI detects maximization by size alone. A window dragged away from
            // the maximized position can still have the same size as the work area.
            WindowBounds::Windowed(bounds)
                if window.is_maximized()
                    && display.as_ref().is_some_and(|display| {
                        let origin = display.visible_bounds().origin;
                        (bounds.origin.x - origin.x).abs() <= px(1.)
                            && (bounds.origin.y - origin.y).abs() <= px(1.)
                    }) =>
            {
                WindowBounds::Maximized(self.settled_windowed_bounds)
            }
            WindowBounds::Windowed(bounds) => {
                self.settled_windowed_bounds = bounds;
                WindowBounds::Windowed(bounds)
            }
            bounds => bounds,
        };
        let display = display.and_then(|display| display.uuid().ok());
        if let Err(error) = self.prefs.save_window(bounds, display) {
            eprintln!("Could not save window bounds: {error}");
        }
    }

    fn window_bounds_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let width = f32::from(window.viewport_size().width);
        if self.last_width > 820. && width <= 820. {
            self.show_projects = false;
        }
        self.last_width = width;
        if let WindowBounds::Windowed(bounds) = window.window_bounds()
            && bounds.size == self.settled_windowed_bounds.size
        {
            // A move with no resize must survive a zoom before the save timer fires.
            self.settled_windowed_bounds.origin = bounds.origin;
        }
        // AppKit reports the intermediate frames of a zoom as ordinary resizes.
        // Keep the previous windowed bounds until the frame stops changing.
        let timer = cx.background_executor().timer(Duration::from_millis(250));
        self.window_save = Some(cx.spawn_in(window, async move |this, cx| {
            timer.await;
            let _ = this.update_in(cx, |this, window, cx| this.save_window(window, cx));
        }));
        cx.notify();
    }

    pub(crate) fn run<T: 'static>(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        job: impl Future<Output = Result<T, String>> + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(value) => done(this, value, window, cx),
                Err(error) => {
                    this.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.data = self.state.store.snapshot();
        self.conversation.update(cx, |chat, cx| chat.refresh(cx));
        cx.notify();
    }

    fn sync_scope(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self
            .project
            .clone()
            .or_else(|| self.standalone.then(|| "standalone".into()));
        if let Some(key) = key
            && let Err(error) = self.prefs.set("kraiven-project", key)
        {
            self.error = Some(error);
        }
        self.conversation.update(cx, |chat, cx| {
            chat.set_scope(self.project.clone(), self.chat.clone(), self.standalone, cx);
        });
        self.inspector.update(cx, |inspector, cx| {
            inspector.set_scope(self.project.clone(), self.standalone, window, cx);
            inspector.set_turn_diff(None, cx);
        });
        cx.notify();
    }

    pub(crate) fn set_scope(
        &mut self,
        project: Option<String>,
        standalone: bool,
        chat: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.project != project || self.standalone != standalone {
            self.project_page = 0;
        }
        self.project = project;
        self.standalone = standalone;
        self.chat = chat;
        self.screen.clear();
        self.return_focus = None;
        let width = f32::from(window.viewport_size().width);
        if width <= 820. {
            self.show_projects = false;
        }
        self.workbench.update(cx, |view, cx| {
            view.activate_tab(self.project.clone(), None, window, cx)
        });
        self.sync_scope(window, cx);
    }

    fn conversation_event(
        &mut self,
        _: &Entity<Conversation>,
        event: &ConversationEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ConversationEvent::ChatSelected(id) => {
                self.chat = Some(id.clone());
                self.refresh(cx);
                if self.standalone {
                    self.standalone_page = 0;
                } else {
                    self.project_page = 0;
                }
                self.sync_scope(window, cx);
            }
            ConversationEvent::WorkspaceChanged => self.refresh(cx),
            ConversationEvent::ActivityChanged => cx.notify(),
            ConversationEvent::FilesChanged => {
                let diff = self.conversation.read(cx).last_diff().map(str::to_owned);
                self.inspector.update(cx, |inspector, cx| {
                    inspector.set_turn_diff(diff, cx);
                    inspector.refresh(window, cx);
                });
                cx.notify();
            }
            ConversationEvent::OpenFile { path, line, column } => {
                self.open_file(
                    path.clone(),
                    line.map(|line| FilePosition {
                        line,
                        column: column.unwrap_or(1),
                    }),
                    window,
                    cx,
                );
            }
            ConversationEvent::OpenAccounts => self.open_screen(Screen::Accounts, window, cx),
            ConversationEvent::ShowArchives => {
                self.open_screen(Screen::Archives(self.project.clone()), window, cx)
            }
            ConversationEvent::NewChat => {
                self.set_scope(self.project.clone(), self.standalone, None, window, cx)
            }
            ConversationEvent::NewStandalone => self.set_scope(None, true, None, window, cx),
            ConversationEvent::AddProject => self.add_project(None, window, cx),
        }
    }

    fn inspector_event(
        &mut self,
        _: &Entity<Inspector>,
        event: &crate::inspector::InspectorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            crate::inspector::InspectorEvent::Open(path) => {
                self.open_file(path.clone(), None, window, cx)
            }
            crate::inspector::InspectorEvent::Menu(position, entries) => {
                self.open_menu(*position, entries.clone(), window, cx)
            }
            crate::inspector::InspectorEvent::Close => {
                self.show_inspector = false;
                window.focus(&self.inspector_focus, cx);
                cx.notify();
            }
            crate::inspector::InspectorEvent::NewFile => {
                self.open_edit(Edit::CreateFile(String::new()), String::new(), window, cx)
            }
        }
    }

    fn open_file(
        &mut self,
        path: String,
        position: Option<FilePosition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.inspector_overlay(f32::from(window.viewport_size().width)) {
            self.show_inspector = false;
        }
        self.workbench.update(cx, |view, cx| {
            view.open_file(self.project.clone(), path, position, window, cx)
        });
        cx.notify();
    }

    pub(crate) fn add_project(
        &mut self,
        group: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add project".into()),
        });
        let state = self.state.clone();
        self.run(
            window,
            cx,
            async move {
                let paths = chosen
                    .await
                    .map_err(|error| error.to_string())?
                    .map_err(|error| error.to_string())?;
                match paths.and_then(|paths| paths.into_iter().next()) {
                    Some(path) => core::add_project(&state, path, group).await.map(Some),
                    None => Ok(None),
                }
            },
            |ui, project, window, cx| {
                if let Some(project) = project {
                    ui.refresh(cx);
                    if let Some(id) = project.group_id {
                        ui.expand_group(&id);
                    }
                    ui.set_scope(Some(project.id), false, None, window, cx);
                }
            },
        );
    }

    pub(crate) fn open_screen(
        &mut self,
        screen: Screen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.screen.is_empty() {
            self.return_focus = window.focused(cx);
        }
        if self.last_width <= 820. {
            self.show_projects = false;
        }
        self.prepare_screen(&screen, window, cx);
        self.screen.push(screen);
        cx.notify();
    }

    pub(crate) fn close_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.screen.pop();
        if let Some(previous) = self.screen.last().cloned() {
            self.prepare_screen(&previous, window, cx);
        } else if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub(crate) fn expand_group(&mut self, id: &str) {
        if self.collapsed.remove(id)
            && let Err(error) = self.prefs.set(
                "kraiven-collapsed-project-folders",
                serde_json::to_string(&self.collapsed).unwrap(),
            )
        {
            self.error = Some(error);
        }
    }

    pub(crate) fn project_removed(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workbench
            .update(cx, |view, cx| view.close_project(id, cx));
        self.refresh(cx);
        if self.project.as_deref() == Some(id) {
            let next = self
                .data
                .projects
                .iter()
                .find(|project| !project.archived)
                .map(|p| p.id.clone());
            self.set_scope(next, false, None, window, cx);
        } else {
            self.screen.retain(|screen| {
                !matches!(screen,
                    Screen::Project(project) | Screen::Archives(Some(project)) if project == id
                )
            });
            cx.notify();
        }
    }

    pub(crate) fn select_history(
        &mut self,
        project: Option<String>,
        chat: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_scope(project.clone(), project.is_none(), Some(chat), window, cx);
    }

    fn open_menu(
        &mut self,
        position: Point<Pixels>,
        entries: Vec<MenuEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay_focus = window.focused(cx);
        let focus: Vec<FocusHandle> = entries
            .iter()
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        if let Some(first) = focus.first() {
            window.focus(first, cx);
        } else {
            window.focus(&self.context_focus, cx);
        }
        self.menu = Some(MenuState {
            position,
            entries,
            focus,
        });
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(focus) = self.overlay_focus.take() {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub(crate) fn run_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_menu(window, cx);
        match command {
            Command::Open(screen) => self.open_screen(screen, window, cx),
            Command::NewProject(group) => self.add_project(group, window, cx),
            Command::NewProjectChat(project) => {
                self.set_scope(Some(project), false, None, window, cx)
            }
            Command::NewStandaloneChat => self.set_scope(None, true, None, window, cx),
            Command::NewTerminal(project) => {
                if self.project.as_ref() != Some(&project) {
                    self.set_scope(Some(project.clone()), false, None, window, cx);
                }
                self.screen.clear();
                self.return_focus = None;
                if self.last_width <= 820. {
                    self.show_projects = false;
                }
                if self.inspector_overlay(self.last_width) {
                    self.show_inspector = false;
                }
                self.workbench
                    .update(cx, |view, cx| view.new_terminal(project, window, cx));
            }
            Command::RemoveProject(project) => self.remove_project(project, window, cx),

            Command::RenameChat(id, title) => {
                self.open_edit(Edit::RenameChat(id), title, window, cx)
            }
            Command::NewFile(folder) => {
                self.open_edit(Edit::CreateFile(folder), String::new(), window, cx)
            }
            Command::ArchiveChat(id, archived) => {
                let state = self.state.clone();
                self.run(
                    window,
                    cx,
                    async move { core::update_chat(&state, id, None, Some(archived)).await },
                    move |ui, chat, window, cx| {
                        if archived && ui.chat.as_ref() == Some(&chat.id) {
                            ui.chat = None;
                            ui.sync_scope(window, cx);
                        }
                        ui.refresh(cx);
                    },
                );
            }
            Command::Reveal(project, path) => {
                let state = self.state.clone();
                self.run(
                    window,
                    cx,
                    async move { core::reveal_project_item(&state, project, path).await },
                    |_, _, _, _| {},
                );
            }
            Command::External(project, path) => {
                let state = self.state.clone();
                self.run(
                    window,
                    cx,
                    async move { core::open_file_externally(&state, project, path).await },
                    |_, _, _, _| {},
                );
            }
            Command::InspectDiff(path) => {
                self.show_inspector = true;
                self.inspector
                    .update(cx, |view, cx| view.pick_change(path, window, cx));
            }
            Command::ToggleDirectory(path) => self
                .inspector
                .update(cx, |view, cx| view.toggle(path, window, cx)),
            Command::RefreshFiles => self
                .inspector
                .update(cx, |view, cx| view.refresh(window, cx)),
            Command::OpenChat(project, chat) => self.select_history(project, chat, window, cx),
            Command::OpenFile(path) => self.open_file(path, None, window, cx),
            Command::Trash(path) => self.trash(path, window, cx),
            Command::Copy(value) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(value)),
        }
    }

    pub(crate) fn remove_project(
        &mut self,
        project: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let working = self.conversation.read(cx).project_busy(&project);
        if working {
            self.error = Some("Stop the active task before removing this project.".into());
            cx.notify();
            return;
        }
        let mut detail = "The original folder and its files will stay on disk.";
        if self
            .workbench
            .read(cx)
            .tabs(Some(&project), cx)
            .iter()
            .any(|tab| tab.dirty)
        {
            detail =
                "The original folder will stay on disk. Unsaved editor changes will be discarded.";
        }
        let reply = window.prompt(
            PromptLevel::Warning,
            "Remove from projects?",
            Some(detail),
            &["Cancel", "Remove Project"],
            cx,
        );
        let state = self.state.clone();
        self.run(
            window,
            cx,
            async move {
                if reply.await.ok() != Some(1) {
                    return Ok(None);
                }
                core::archive_project(&state, project.clone())?;
                Ok(Some(project))
            },
            |ui, value, window, cx| {
                if let Some(project) = value {
                    ui.project_removed(&project, window, cx);
                }
            },
        );
    }

    fn trash(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.project.clone();
        if self
            .workbench
            .read(cx)
            .is_busy_under(scope.as_deref(), &path, cx)
        {
            self.error =
                Some("Wait for the file operation to finish before moving it to the Trash.".into());
            cx.notify();
            return;
        }
        let dirty = self
            .workbench
            .read(cx)
            .is_dirty_under(scope.as_deref(), &path, cx);
        let detail = if dirty {
            "Unsaved changes to this item will be discarded."
        } else {
            "You can recover the item from the Trash in Finder."
        };
        let dialog = window.prompt(
            PromptLevel::Warning,
            &format!("Move “{path}” to the Trash?"),
            Some(detail),
            &["Cancel", "Move to Trash"],
            cx,
        );
        let state = self.state.clone();
        self.run(
            window,
            cx,
            async move {
                if dialog.await.ok() != Some(1) {
                    return Ok(None);
                }
                core::move_to_trash(&state, scope.clone(), path.clone()).await?;
                Ok(Some((scope, path)))
            },
            |ui, value, window, cx| {
                if let Some((scope, path)) = value {
                    ui.workbench.update(cx, |view, cx| {
                        view.remove_under(scope.as_deref(), &path, cx)
                    });
                    ui.inspector.update(cx, |view, cx| view.refresh(window, cx));
                }
            },
        );
    }

    fn open_edit(
        &mut self,
        edit: Edit,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay_focus = window.focused(cx);
        self.edit = Some(edit);
        self.error = None;
        self.edit_input
            .update(cx, |input, cx| input.set_value(value, cx));
        window.focus(&self.edit_input.focus_handle(cx), cx);
        cx.notify();
    }

    fn close_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit = None;
        if let Some(focus) = self.overlay_focus.take() {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn submit_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.clone() else {
            return;
        };
        let value = self.edit_input.read(cx).value().trim().to_owned();
        if value.is_empty() {
            return;
        }
        let state = self.state.clone();
        match edit {
            Edit::RenameChat(chat) => self.run(
                window,
                cx,
                async move { core::update_chat(&state, chat, Some(value), None).await },
                |ui, _, window, cx| {
                    ui.close_edit(window, cx);
                    ui.refresh(cx);
                },
            ),
            Edit::CreateFile(folder) => {
                let scope = self.project.clone();
                self.run(
                    window,
                    cx,
                    async move { core::create_file(&state, scope, folder, value).await },
                    |ui, path, window, cx| {
                        ui.close_edit(window, cx);
                        ui.inspector.update(cx, |view, cx| view.refresh(window, cx));
                        ui.open_file(path, None, window, cx);
                    },
                );
            }
        }
    }

    fn inspector_overlay(&self, width: f32) -> bool {
        self.show_inspector
            && self.screen.is_empty()
            && (width <= 620. || (self.show_projects && width <= 940.))
    }

    pub(crate) fn menu_trigger(
        &self,
        element: Stateful<gpui::Div>,
        entries: Vec<MenuEntry>,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let keyboard = entries.clone();
        element
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ui, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    ui.open_menu(event.position, entries.clone(), window, cx);
                }),
            )
            .on_key_down(
                cx.listener(move |ui, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "f10" && event.keystroke.modifiers.shift {
                        cx.stop_propagation();
                        ui.open_menu(window.mouse_position(), keyboard.clone(), window, cx);
                    }
                }),
            )
    }

    fn resize_panel(&mut self, side: Side, delta: f32, from: f32, persist: bool) {
        let (minimum, maximum) = self.panel_limits(side, self.last_width);
        let width = (from + delta).clamp(minimum, maximum);
        match side {
            Side::Projects => self.projects_width = Some(width),
            Side::Inspector => self.inspector_width = Some(width),
        }
        if persist && let Err(error) = self.prefs.set(width_key(side), width.round().to_string()) {
            self.error = Some(error);
        }
    }

    fn panel_sizes(&self, viewport: f32) -> [(f32, f32, f32); 2] {
        let budget = viewport - 350.;
        let compact = viewport <= 1120.;
        let projects_docked = self.show_projects && viewport > 820.;
        let inspector_docked =
            self.show_inspector && !self.inspector_overlay(viewport) && self.screen.is_empty();
        let project_max = if projects_docked {
            budget - if inspector_docked { 200. } else { 0. }
        } else {
            viewport - 64.
        }
        .clamp(165., 420.);
        let project_width = self
            .projects_width
            .unwrap_or(if compact { 205. } else { 236. })
            .clamp(165., project_max);
        let inspector_max = if inspector_docked {
            budget - if projects_docked { project_width } else { 0. }
        } else {
            viewport - 64.
        }
        .clamp(200., 530.);
        let inspector_width = self
            .inspector_width
            .unwrap_or(if compact { 260. } else { 310. })
            .clamp(200., inspector_max);
        let project_max = if projects_docked && inspector_docked {
            project_max.min(budget - inspector_width).max(165.)
        } else {
            project_max
        };
        [
            (project_width, 165., project_max),
            (inspector_width, 200., inspector_max),
        ]
    }

    fn panel_limits(&self, side: Side, viewport: f32) -> (f32, f32) {
        let [projects, inspector] = self.panel_sizes(viewport);
        let (_, min, max) = if side == Side::Projects {
            projects
        } else {
            inspector
        };
        (min, max)
    }

    fn panel_width(&self, side: Side, viewport: f32) -> f32 {
        let [projects, inspector] = self.panel_sizes(viewport);
        if side == Side::Projects {
            projects.0
        } else {
            inspector.0
        }
    }

    fn separator(&self, side: Side, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let left = side == Side::Inspector;
        let direction = if left { -1. } else { 1. };
        div()
            .id(if left {
                "files-resize"
            } else {
                "projects-resize"
            })
            .role(Role::Splitter)
            .focusable()
            .tab_stop(true)
            .aria_label(if left {
                "Resize file explorer"
            } else {
                "Resize projects"
            })
            .absolute()
            .top_0()
            .bottom_0()
            .when(left, |el| el.left_0())
            .when(!left, |el| el.right_0())
            .w(px(6.))
            .cursor_col_resize()
            .hover(|style| style.bg(rgb(LINE)))
            .focus(|style| style.bg(rgb(ACCENT)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    ui.drag = Some(Drag {
                        side,
                        x: event.position.x,
                        width,
                    });
                }),
            )
            .on_key_down(cx.listener(move |ui, event: &gpui::KeyDownEvent, _, cx| {
                let step = if event.keystroke.modifiers.shift {
                    32.
                } else {
                    8.
                };
                let delta = match event.keystroke.key.as_str() {
                    "left" => -step * direction,
                    "right" => step * direction,
                    "home" => -1000.,
                    "end" => 1000.,
                    _ => return,
                };
                cx.stop_propagation();
                ui.resize_panel(side, delta, width, true);
                cx.notify();
            }))
            .into_any_element()
    }

    fn topbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let project = self
            .data
            .projects
            .iter()
            .find(|project| Some(&project.id) == self.project.as_ref());
        let chat = self
            .data
            .chats
            .iter()
            .find(|chat| Some(&chat.id) == self.chat.as_ref());
        let active_screen = self.screen.last();
        let focus_project = match active_screen {
            Some(Screen::Project(id) | Screen::Archives(Some(id))) => {
                self.data.projects.iter().find(|p| p.id == *id).or(project)
            }
            _ => project,
        };
        let crumb = match active_screen {
            Some(Screen::Group(Some(id))) => self
                .data
                .project_groups
                .iter()
                .find(|group| group.id == *id)
                .map(|group| group.name.as_str())
                .unwrap_or("Project folder"),
            Some(Screen::Group(None)) => "New project folder",
            Some(Screen::Archives(None)) => "Standalone chats",
            _ => focus_project
                .map(|project| project.name.as_str())
                .unwrap_or(if self.standalone {
                    "Standalone chats"
                } else {
                    "Workspace"
                }),
        };
        let account = self
            .conversation
            .read(cx)
            .active_account()
            .and_then(|id| self.data.accounts.iter().find(|account| account.id == id))
            .map(|account| account.label.as_str())
            .unwrap_or("Accounts");
        let workbench = self.workbench.read(cx);
        let active_work_tab = workbench.active_tab(self.project.as_deref());
        let work_title = active_work_tab
            .and_then(|id| {
                workbench
                    .tabs(self.project.as_deref(), cx)
                    .into_iter()
                    .find(|tab| tab.id == id)
            })
            .map(|tab| tab.title);
        let detail = match active_screen {
            Some(Screen::Accounts) => Some("Accounts".into()),
            Some(Screen::Usage) => Some("Usage".into()),
            Some(Screen::Project(_)) => Some("Settings".into()),
            Some(Screen::Group(_)) => None,
            Some(Screen::Archives(_)) => Some("Archived".into()),
            None if self.project.is_some() || self.standalone => {
                work_title.or_else(|| Some(chat.map_or("Chat".into(), |chat| chat.title.clone())))
            }
            None => None,
        };
        let projects = icon_button(
            "toggle-projects",
            "Toggle projects",
            "panel-left",
            if self.show_projects { TEXT } else { MUTED },
        )
        .when(self.show_projects, |el| el.bg(rgb(CONTROL)))
        .track_focus(&self.projects_focus)
        .on_click(cx.listener(|ui, _, window, cx| {
            ui.show_projects = !ui.show_projects;
            let width = f32::from(window.viewport_size().width);
            if ui.show_projects && width <= 940. {
                ui.show_inspector = false;
            }
            if ui.show_projects && width <= 820. {
                window.focus(&ui.project_panel_focus, cx);
            }
            cx.notify();
        }));
        let close_or_files = if !self.screen.is_empty() {
            icon_button("close-screen", "Close screen (Esc)", "x", MUTED)
                .on_click(cx.listener(|ui, _, window, cx| ui.close_screen(window, cx)))
        } else {
            icon_button(
                "toggle-inspector",
                "Toggle file explorer",
                "panel-right",
                if self.show_inspector { TEXT } else { MUTED },
            )
            .when(self.show_inspector, |el| el.bg(rgb(CONTROL)))
            .track_focus(&self.inspector_focus)
            .on_click(cx.listener(|ui, _, window, cx| {
                ui.show_inspector = !ui.show_inspector;
                if ui.show_inspector && f32::from(window.viewport_size().width) <= 820. {
                    ui.show_projects = false;
                }
                if ui.inspector_overlay(f32::from(window.viewport_size().width)) {
                    window.focus(&ui.inspector.read(cx).focus_handle(cx), cx);
                }
                cx.notify();
            }))
        };
        let brand = div()
            .flex()
            .items_center()
            .gap(px(9.))
            .flex_none()
            .text_size(px(16.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(
                div()
                    .size(px(24.))
                    .rounded(px(6.))
                    .bg(rgb(0x273d35))
                    .border_1()
                    .border_color(rgb(0x3c5a4d))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("kraiven", 16., ACCENT)),
            )
            .child("Kraiven");
        let breadcrumb_icon = if matches!(active_screen, Some(Screen::Group(_))) {
            "folder-tree"
        } else {
            "folder"
        };
        div()
            .h(px(51.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .bg(rgb(CHROME))
            .border_b_1()
            .border_color(rgb(LINE))
            .pl(px(86.))
            .pr(px(12.))
            .child(brand.on_mouse_down(MouseButton::Left, drag_titlebar))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .gap(px(8.))
                    .child(projects)
                    .child(div().flex_none().w(px(1.)).h(px(17.)).bg(rgb(LINE)))
                    .child(icon(breadcrumb_icon, 15., MUTED))
                    .child(
                        if let Some(project) = focus_project.filter(|_| {
                            !matches!(
                                active_screen,
                                Some(Screen::Group(_) | Screen::Archives(None))
                            )
                        }) {
                            self.menu_trigger(
                                div()
                                    .id("breadcrumb-project")
                                    .focusable()
                                    .tab_stop(!self.show_projects)
                                    .max_w(px(155.))
                                    .truncate()
                                    .child(crumb.to_owned()),
                                project_menu(project),
                                cx,
                            )
                            .into_any_element()
                        } else {
                            div()
                                .max_w(px(155.))
                                .truncate()
                                .child(crumb.to_owned())
                                .into_any_element()
                        },
                    )
                    .when_some(detail, |el, detail| {
                        el.child(icon("chevron-right", 13., MUTED)).child(
                            if let Some(chat) = chat
                                .filter(|_| active_screen.is_none() && active_work_tab.is_none())
                            {
                                self.menu_trigger(
                                    div()
                                        .id("breadcrumb-chat")
                                        .focusable()
                                        .tab_stop(!self.show_projects)
                                        .min_w_0()
                                        .max_w(px(280.))
                                        .truncate()
                                        .text_color(rgb(MUTED))
                                        .child(detail),
                                    chat_menu(chat),
                                    cx,
                                )
                                .into_any_element()
                            } else {
                                div()
                                    .min_w_0()
                                    .max_w(px(280.))
                                    .truncate()
                                    .text_color(rgb(MUTED))
                                    .child(detail)
                                    .into_any_element()
                            },
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .on_mouse_down(MouseButton::Left, drag_titlebar),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(
                        button(
                            "usage",
                            "Usage",
                            labeled_icon("chart-no-axes-column-increasing", "Usage", MUTED),
                        )
                        .text_color(rgb(MUTED))
                        .when(active_screen == Some(&Screen::Usage), |el| {
                            el.bg(rgb(CONTROL)).text_color(rgb(TEXT))
                        })
                        .on_click(cx.listener(|ui, _, window, cx| {
                            if ui.screen.last() == Some(&Screen::Usage) {
                                ui.close_screen(window, cx);
                            } else {
                                ui.open_screen(Screen::Usage, window, cx);
                            }
                        })),
                    )
                    .child(
                        button(
                            "accounts",
                            "Accounts",
                            labeled_icon("circle-user-round", account.to_owned(), MUTED),
                        )
                        .max_w(px(142.))
                        .text_color(rgb(MUTED))
                        .when(active_screen == Some(&Screen::Accounts), |el| {
                            el.bg(rgb(CONTROL)).text_color(rgb(TEXT))
                        })
                        .on_click(cx.listener(|ui, _, window, cx| {
                            if ui.screen.last() == Some(&Screen::Accounts) {
                                ui.close_screen(window, cx);
                            } else {
                                ui.open_screen(Screen::Accounts, window, cx);
                            }
                        })),
                    )
                    .child(close_or_files),
            )
            .into_any_element()
    }

    fn sidebar(&self, width: f32, overlay: bool, cx: &mut Context<Self>) -> AnyElement {
        let active_projects: Vec<_> = self
            .data
            .projects
            .iter()
            .filter(|project| !project.archived)
            .collect();
        let body = div()
            .id("projects-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(8.))
            .children(
                self.data
                    .project_groups
                    .iter()
                    .map(|group| self.group_row(group, &active_projects, cx)),
            )
            .children(
                active_projects
                    .iter()
                    .filter(|project| {
                        !self
                            .data
                            .project_groups
                            .iter()
                            .any(|group| Some(&group.id) == project.group_id.as_ref())
                    })
                    .map(|project| self.project_row(project, cx)),
            )
            .when(
                active_projects.is_empty() && self.data.project_groups.is_empty(),
                |el| {
                    el.child(
                        div()
                            .px(px(8.))
                            .py(px(8.))
                            .text_color(rgb(MUTED))
                            .child("Your projects will appear here."),
                    )
                },
            )
            .child(self.standalone_section(cx));
        div()
            .id("projects-panel")
            .track_focus(&self.project_panel_focus)
            .tab_group()
            .aria_label("Projects and chats")
            .relative()
            .h_full()
            .w(px(width))
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgb(RAIL))
            .border_r_1()
            .border_color(rgb(LINE))
            .when(overlay, |el| {
                el.absolute().left_0().top_0().bottom_0().shadow_lg()
            })
            .child(
                div()
                    .h(px(50.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt(px(4.))
                    .pl(px(17.))
                    .pr(px(10.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Projects"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .child(
                                icon_button(
                                    "new-project-folder",
                                    "New project folder",
                                    "folder-plus",
                                    MUTED,
                                )
                                .on_click(cx.listener(
                                    |ui, _, window, cx| {
                                        ui.open_screen(Screen::Group(None), window, cx)
                                    },
                                )),
                            )
                            .child(
                                icon_button("add-project", "Add project", "plus", MUTED).on_click(
                                    cx.listener(|ui, _, window, cx| {
                                        ui.add_project(None, window, cx)
                                    }),
                                ),
                            ),
                    ),
            )
            .child(body)
            .child(self.render_account_usage(cx))
            .child(self.separator(Side::Projects, width, cx))
            .into_any_element()
    }

    fn group_row(
        &self,
        group: &ProjectGroup,
        projects: &[&Project],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = group.id.clone();
        let expanded = !self.collapsed.contains(&id);
        let selected = self.screen.last() == Some(&Screen::Group(Some(id.clone())));
        let options = vec![
            MenuEntry {
                title: "Add project",
                icon: "plus",
                command: Command::NewProject(Some(id.clone())),
            },
            MenuEntry {
                title: "Folder settings",
                icon: "sliders-horizontal",
                command: Command::Open(Screen::Group(Some(id.clone()))),
            },
        ];
        let toggle_id = id.clone();
        let toggle = button(
            SharedString::from(format!("group-{id}")),
            group.name.clone(),
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .w_full()
                .min_w_0()
                .child(icon(
                    if expanded {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    13.,
                    MUTED,
                ))
                .child(labeled_icon(
                    "folder-tree",
                    group.name.clone(),
                    if selected { ACCENT } else { MUTED },
                )),
        )
        .min_w_0()
        .flex_1()
        .justify_start()
        .aria_expanded(expanded)
        .on_click(cx.listener(move |ui, _, _, cx| {
            if !ui.collapsed.remove(&toggle_id) {
                ui.collapsed.insert(toggle_id.clone());
            }
            if let Err(error) = ui.prefs.set(
                "kraiven-collapsed-project-folders",
                serde_json::to_string(&ui.collapsed).unwrap(),
            ) {
                ui.error = Some(error);
            }
            cx.notify();
        }));
        let children: Vec<_> = projects
            .iter()
            .filter(|project| project.group_id.as_deref() == Some(&id))
            .copied()
            .collect();
        let add_id = id.clone();
        let settings_id = id.clone();
        let empty_id = id.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(1.))
                    .h(px(32.))
                    .rounded(px(6.))
                    .when(selected, |el| el.bg(rgb(SELECTED)).text_color(rgb(ACCENT)))
                    .child(self.menu_trigger(toggle, options, cx))
                    .child(
                        icon_button(
                            SharedString::from(format!("add-to-group-{id}")),
                            "Add project",
                            "plus",
                            MUTED,
                        )
                        .w(px(25.))
                        .on_click(cx.listener(move |ui, _, window, cx| {
                            ui.add_project(Some(add_id.clone()), window, cx)
                        })),
                    )
                    .child(
                        icon_button(
                            SharedString::from(format!("group-settings-{id}")),
                            "Folder settings",
                            "sliders-horizontal",
                            MUTED,
                        )
                        .w(px(25.))
                        .on_click(cx.listener(move |ui, _, window, cx| {
                            ui.open_screen(Screen::Group(Some(settings_id.clone())), window, cx)
                        })),
                    ),
            )
            .when(expanded, |el| {
                el.child(
                    div()
                        .pl(px(13.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .children(children.iter().map(|project| self.project_row(project, cx)))
                        .when(children.is_empty(), |el| {
                            el.child(
                                button(
                                    SharedString::from(format!("empty-folder-{empty_id}")),
                                    "Add project",
                                    labeled_icon("plus", "Add project", MUTED),
                                )
                                .justify_start()
                                .text_color(rgb(MUTED))
                                .on_click(cx.listener(
                                    move |ui, _, window, cx| {
                                        ui.add_project(Some(empty_id.clone()), window, cx)
                                    },
                                )),
                            )
                        }),
                )
            })
            .into_any_element()
    }

    fn project_row(&self, project: &Project, cx: &mut Context<Self>) -> AnyElement {
        let active = Some(&project.id) == self.project.as_ref();
        let id = project.id.clone();
        let options = project_menu(project);
        let project_id = id.clone();
        let row = button(
            SharedString::from(format!("project-{id}")),
            project.name.clone(),
            labeled_icon(
                "folder",
                project.name.clone(),
                if active { ACCENT } else { MUTED },
            ),
        )
        .h(px(32.))
        .justify_start()
        .w_full()
        .min_w_0()
        .aria_selected(active)
        .when(active, |el| {
            el.bg(rgb(SELECTED))
                .text_color(rgb(ACCENT))
                .border_1()
                .border_color(rgb(0x334940))
        })
        .on_click(cx.listener(move |ui, _, window, cx| {
            let current = if ui.project.as_ref() == Some(&project_id) {
                ui.chat.clone()
            } else {
                None
            };
            ui.set_scope(Some(project_id.clone()), false, current, window, cx);
        }));
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(self.menu_trigger(row, options, cx))
            .when(active, |el| {
                let new_id = id.clone();
                el.child(
                    div()
                        .pl(px(13.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            button(
                                SharedString::from(format!("new-chat-{id}")),
                                "New chat",
                                labeled_icon("plus", "New chat", MUTED),
                            )
                            .justify_start()
                            .text_color(rgb(MUTED))
                            .on_click(cx.listener(
                                move |ui, _, window, cx| {
                                    ui.set_scope(Some(new_id.clone()), false, None, window, cx)
                                },
                            )),
                        )
                        .child(self.chat_list(Some(&id), self.project_page, false, cx)),
                )
            })
            .into_any_element()
    }

    fn standalone_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let expanded = self.standalone_expanded;
        let row = button(
            "standalone-toggle",
            "Standalone chats",
            labeled_icon(
                if expanded {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                "Standalone chats",
                MUTED,
            ),
        )
        .flex_1()
        .min_w_0()
        .justify_start()
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .aria_expanded(expanded)
        .on_click(cx.listener(|ui, _, _, cx| {
            ui.standalone_expanded = !ui.standalone_expanded;
            if let Err(error) = ui.prefs.set(
                "kraiven-standalone-expanded",
                ui.standalone_expanded.to_string(),
            ) {
                ui.error = Some(error);
            }
            cx.notify();
        }));
        div()
            .mt(px(12.))
            .pt(px(6.))
            .border_t_1()
            .border_color(rgb(LINE))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(self.menu_trigger(
                        row,
                        vec![
                            MenuEntry {
                                title: "New standalone chat",
                                icon: "plus",
                                command: Command::NewStandaloneChat,
                            },
                            MenuEntry {
                                title: "Archived chats",
                                icon: "archive",
                                command: Command::Open(Screen::Archives(None)),
                            },
                            MenuEntry {
                                title: "Reveal working folder",
                                icon: "folder-open",
                                command: Command::Reveal(None, String::new()),
                            },
                        ],
                        cx,
                    ))
                    .child(
                        icon_button("new-standalone", "New standalone chat", "plus", MUTED)
                            .on_click(cx.listener(|ui, _, window, cx| {
                                ui.set_scope(None, true, None, window, cx)
                            })),
                    ),
            )
            .when(expanded, |el| {
                el.child(div().pl(px(9.)).child(self.chat_list(
                    None,
                    self.standalone_page,
                    true,
                    cx,
                )))
            })
            .into_any_element()
    }

    fn chat_list(
        &self,
        project: Option<&str>,
        page: usize,
        standalone: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const PAGE_SIZE: usize = 12;
        let chats: Vec<_> = self
            .data
            .chats
            .iter()
            .filter(|chat| chat.project_id.as_deref() == project && !chat.archived)
            .collect();
        let total = chats.len();
        let page = page.min(total.saturating_sub(1) / PAGE_SIZE);
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(
                chats
                    .into_iter()
                    .skip(page * PAGE_SIZE)
                    .take(PAGE_SIZE)
                    .map(|chat| self.chat_row(chat, cx)),
            )
            .when(total > PAGE_SIZE, |el| {
                let id = if standalone { "standalone" } else { "project" };
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .py(px(2.))
                        .px(px(5.))
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child(
                            icon_button(
                                SharedString::from(format!("previous-{id}")),
                                "Previous page",
                                "chevron-left",
                                MUTED,
                            )
                            .on_click(cx.listener(
                                move |ui, _, _, cx| {
                                    let value = if standalone {
                                        &mut ui.standalone_page
                                    } else {
                                        &mut ui.project_page
                                    };
                                    *value = page.saturating_sub(1);
                                    cx.notify();
                                },
                            )),
                        )
                        .child(format!(
                            "{}–{} of {total}",
                            page * PAGE_SIZE + 1,
                            total.min((page + 1) * PAGE_SIZE)
                        ))
                        .child(
                            icon_button(
                                SharedString::from(format!("next-{id}")),
                                "Next page",
                                "chevron-right",
                                MUTED,
                            )
                            .on_click(cx.listener(
                                move |ui, _, _, cx| {
                                    let value = if standalone {
                                        &mut ui.standalone_page
                                    } else {
                                        &mut ui.project_page
                                    };
                                    *value = (page + 1).min(total.saturating_sub(1) / PAGE_SIZE);
                                    cx.notify();
                                },
                            )),
                        ),
                )
            })
            .into_any_element()
    }

    fn chat_row(&self, chat: &Chat, cx: &mut Context<Self>) -> AnyElement {
        let active = Some(&chat.id) == self.chat.as_ref() && self.screen.is_empty();
        let selection = chat.id.clone();
        let project = chat.project_id.clone();
        let activity = self.conversation.read(cx).activity(&chat.id);
        let body = div()
            .flex()
            .items_center()
            .w_full()
            .gap(px(6.))
            .min_w_0()
            .child(labeled_icon(
                "message-square",
                chat.title.clone(),
                if active { ACCENT } else { MUTED },
            ))
            .when_some(activity, |el, status| {
                let (name, color) = match status {
                    ChatActivity::Working => ("loader-circle", ACCENT),
                    ChatActivity::Attention => ("circle-alert", WARN),
                    ChatActivity::Unread => ("circle-dot", ACCENT),
                };
                el.child(div().ml_auto().flex_none().child(icon(name, 12., color)))
            });
        let el = button(
            SharedString::from(format!("chat-{}", chat.id)),
            chat.title.clone(),
            body,
        )
        .h(px(29.))
        .justify_start()
        .min_w_0()
        .aria_selected(active)
        .text_color(rgb(if active { ACCENT } else { MUTED }))
        .when(active, |el| el.bg(rgb(SELECTED)))
        .on_click(cx.listener(move |ui, _, window, cx| {
            ui.set_scope(
                project.clone(),
                project.is_none(),
                Some(selection.clone()),
                window,
                cx,
            )
        }));
        self.menu_trigger(el, chat_menu(chat), cx)
            .into_any_element()
    }

    fn tabs(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = self.workbench.read(cx);
        let tabs = view.tabs(self.project.as_deref(), cx);
        if tabs.is_empty() && self.project.is_none() {
            return None;
        }
        let active = view.active_tab(self.project.as_deref());
        let mut row = div()
            .id("work-tabs")
            .h(px(36.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(9.))
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(LINE))
            .overflow_x_scroll()
            .child(
                button(
                    "chat-tab",
                    "Chat",
                    labeled_icon("message-square", "Chat", MUTED),
                )
                .h(px(36.))
                .rounded_none()
                .when(active.is_none(), |el| {
                    el.border_b_2()
                        .border_color(rgb(ACCENT))
                        .text_color(rgb(ACCENT))
                })
                .on_click(cx.listener(|ui, _, window, cx| {
                    ui.workbench.update(cx, |view, cx| {
                        view.activate_tab(ui.project.clone(), None, window, cx)
                    });
                    window.focus(&ui.focus, cx);
                })),
            );
        for tab in tabs {
            let id = tab.id;
            let name = match tab.kind {
                WorkTabKind::File => "file-code2",
                WorkTabKind::Terminal => "square-terminal",
            };
            let title = div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(labeled_icon(name, tab.title.clone(), MUTED))
                .when(tab.dirty, |el| {
                    el.child(div().size(px(6.)).rounded_full().bg(rgb(WARN)))
                });
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .h(px(36.))
                    .rounded_none()
                    .when(active == Some(id), |el| {
                        el.border_b_2()
                            .border_color(rgb(ACCENT))
                            .text_color(rgb(ACCENT))
                    })
                    .child(
                        button(("work-tab", id), tab.title, title)
                            .max_w(px(210.))
                            .on_click(cx.listener(move |ui, _, window, cx| {
                                ui.workbench.update(cx, |view, cx| {
                                    view.activate_tab(ui.project.clone(), Some(id), window, cx)
                                })
                            })),
                    )
                    .child(
                        icon_button(("close-work-tab", id), "Close tab", "x", MUTED)
                            .w(px(22.))
                            .on_click(cx.listener(move |ui, _, window, cx| {
                                ui.workbench.update(cx, |view, cx| {
                                    view.close_tab(ui.project.clone(), id, window, cx)
                                })
                            })),
                    ),
            );
        }
        if let Some(project) = self.project.clone() {
            let add = project.clone();
            row =
                row.child(div().flex_1().min_w_0())
                    .child(
                        icon_button("new-terminal", "New terminal", "square-terminal", MUTED)
                            .on_click(cx.listener(move |ui, _, window, cx| {
                                ui.run_command(Command::NewTerminal(add.clone()), window, cx)
                            })),
                    )
                    .child(
                        self.workbench
                            .update(cx, |view, cx| view.quick_commands(project, window, cx)),
                    );
        }
        Some(row.into_any_element())
    }

    fn statusbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let inspector = self.inspector.read(cx);
        let project = self
            .data
            .projects
            .iter()
            .find(|project| self.project.as_ref() == Some(&project.id));
        let profile = self
            .conversation
            .read(cx)
            .active_account()
            .and_then(|id| self.data.accounts.iter().find(|profile| profile.id == id));
        let (image, location) = if let Some(branch) = inspector.branch() {
            ("git-branch", branch)
        } else if let Some(project) = project {
            ("folder", project.name.as_str())
        } else {
            (
                "folder",
                if self.standalone {
                    "Standalone chats"
                } else {
                    "Local workspace"
                },
            )
        };
        let count = inspector.change_count();
        div()
            .h(px(27.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(11.))
            .px(px(12.))
            .bg(rgb(RAIL))
            .border_t_1()
            .border_color(rgb(LINE))
            .text_size(px(11.))
            .text_color(rgb(MUTED))
            .child(
                div()
                    .min_w_0()
                    .child(labeled_icon(image, location.to_owned(), MUTED)),
            )
            .when(count > 0, |el| {
                el.child(
                    button(
                        "status-changes",
                        "Show changes",
                        format!("{count} {}", if count == 1 { "change" } else { "changes" }),
                    )
                    .h(px(23.))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.screen.clear();
                        ui.show_inspector = true;
                        if ui.last_width <= 820. {
                            ui.show_projects = false;
                        }
                        ui.inspector.update(cx, |view, cx| view.show_changes(cx));
                        cx.notify();
                    })),
                )
            })
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(
                        div()
                            .size(px(6.))
                            .rounded_full()
                            .bg(rgb(if profile.is_some() { ACCENT } else { MUTED })),
                    )
                    .child(
                        profile
                            .map(|profile| format!("Codex · {}", profile.label))
                            .unwrap_or_else(|| "Codex disconnected".into()),
                    ),
            )
            .into_any_element()
    }

    fn context_overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let position = menu.position;
        let entries = menu.entries.clone();
        let focus = menu.focus.clone();
        let size = window.viewport_size();
        let left = position.x.min(size.width - px(220.)).max(px(4.));
        let top = position
            .y
            .min(size.height - px(entries.len() as f32 * 33. + 10.))
            .max(px(4.));
        Some(
            div()
                .id("context-overlay")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|ui, _, window, cx| ui.close_menu(window, cx)),
                )
                .child(
                    div()
                        .id("context-menu")
                        .track_focus(&self.context_focus)
                        .role(Role::Menu)
                        .absolute()
                        .left(left)
                        .top(top)
                        .w(px(213.))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(0x3c504a))
                        .rounded(px(8.))
                        .p(px(4.))
                        .shadow_lg()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_key_down(cx.listener(|ui, event: &gpui::KeyDownEvent, window, cx| {
                            let Some(menu) = ui.menu.as_ref() else {
                                return;
                            };
                            let count = menu.focus.len();
                            if count == 0 {
                                return;
                            }
                            let current = menu
                                .focus
                                .iter()
                                .position(|focus| focus.is_focused(window))
                                .unwrap_or(0);
                            let next = match event.keystroke.key.as_str() {
                                "down" => (current + 1) % count,
                                "up" => (current + count - 1) % count,
                                "home" => 0,
                                "end" => count - 1,
                                "tab" => {
                                    ui.close_menu(window, cx);
                                    return;
                                }
                                _ => return,
                            };
                            window.focus(&menu.focus[next], cx);
                            cx.stop_propagation();
                        }))
                        .children(entries.into_iter().enumerate().map(|(index, item)| {
                            button(
                                ("menu-entry", index),
                                item.title,
                                labeled_icon(item.icon, item.title, MUTED),
                            )
                            .role(Role::MenuItem)
                            .w_full()
                            .justify_start()
                            .track_focus(&focus[index])
                            .on_click(cx.listener(
                                move |ui, _, window, cx| {
                                    ui.run_command(item.command.clone(), window, cx)
                                },
                            ))
                        })),
                )
                .into_any_element(),
        )
    }

    fn edit_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (title, submit) = match self.edit {
            Some(Edit::CreateFile(_)) => ("New file", "Create"),
            Some(Edit::RenameChat(_)) => ("Rename chat", "Save"),
            None => return None,
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x050c09a0))
                .child(
                    div()
                        .id("edit-dialog")
                        .w(px(360.))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(LINE))
                        .rounded(px(10.))
                        .p(px(16.))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(px(11.))
                        .role(Role::Dialog)
                        .aria_label(title)
                        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                        .child(
                            div()
                                .w_full()
                                .bg(rgb(CONTROL))
                                .border_1()
                                .border_color(rgb(0x6b8278))
                                .rounded(px(6.))
                                .child(self.edit_input.clone()),
                        )
                        .when_some(self.error.clone(), |el, error| {
                            el.child(
                                div()
                                    .id("edit-error")
                                    .role(Role::Alert)
                                    .text_color(rgb(ERROR))
                                    .child(error),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(6.))
                                .child(button("cancel-edit", "Cancel", "Cancel").on_click(
                                    cx.listener(|ui, _, window, cx| ui.close_edit(window, cx)),
                                ))
                                .child(
                                    button("save-edit", submit, submit)
                                        .bg(rgb(ACCENT))
                                        .text_color(rgb(0x122a22))
                                        .on_click(cx.listener(|ui, _, window, cx| {
                                            ui.submit_edit(window, cx)
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = f32::from(window.viewport_size().width);
        let projects_overlay = self.show_projects && width <= 820.;
        let show_inspector = self.show_inspector && self.screen.is_empty();
        let inspector_overlay = self.inspector_overlay(width);
        let proj_width = self.panel_width(Side::Projects, width);
        let insp_width = self.panel_width(Side::Inspector, width);
        let work_view = self.workbench.read(cx).view(self.project.as_deref());
        let chat_visible = work_view.is_none()
            && self.screen.is_empty()
            && !projects_overlay
            && !inspector_overlay;
        self.conversation
            .update(cx, |chat, cx| chat.set_visible(chat_visible, cx));
        let child = if self.screen.is_empty() {
            div()
                .size_full()
                .flex()
                .flex_col()
                .min_h_0()
                .min_w_0()
                .children(
                    self.workbench
                        .update(cx, |view, cx| view.notice(self.project.as_deref(), cx)),
                )
                .when_some(self.tabs(window, cx), |el, tabs| el.child(tabs))
                .child(
                    div()
                        .flex_1()
                        .relative()
                        .min_h_0()
                        .min_w_0()
                        .overflow_hidden()
                        .child(work_view.unwrap_or_else(|| self.conversation.clone().into())),
                )
                .into_any_element()
        } else {
            self.render_screen(window, cx)
        };
        let error = self.error.clone();
        let inspector = || {
            div()
                .relative()
                .h_full()
                .w(px(insp_width))
                .flex_none()
                .bg(rgb(PANEL))
                .border_l_1()
                .border_color(rgb(LINE))
                .when(inspector_overlay, |el| {
                    el.absolute().right_0().top_0().bottom_0().shadow_lg()
                })
                .child(self.inspector.clone())
                .child(self.separator(Side::Inspector, insp_width, cx))
        };
        let right = show_inspector.then(inspector);
        let left =
            (self.show_projects && !projects_overlay).then(|| self.sidebar(proj_width, false, cx));
        let context_menu = self.context_overlay(window, cx);
        let edit_overlay = self.edit_overlay(cx);
        let terminal_overlay = self
            .workbench
            .update(cx, |view, cx| view.overlay(window, cx));
        let mut desk = div().relative().flex_1().min_h_0().min_w_0().flex().child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .when_some(error, |el, error| {
                    el.child(
                        div()
                            .id("workspace-error")
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .bg(rgb(0x392724))
                            .text_color(rgb(ERROR))
                            .px(px(12.))
                            .py(px(4.))
                            .role(Role::Alert)
                            .child(error)
                            .child(
                                icon_button("dismiss-error", "Dismiss notice", "x", ERROR)
                                    .on_click(cx.listener(|ui, _, _, cx| {
                                        ui.error = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                })
                .child(div().flex_1().min_h_0().min_w_0().child(child)),
        );
        let docked_left = if projects_overlay { None } else { left };
        if let Some(left) = docked_left {
            desk = div()
                .relative()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .flex()
                .child(left)
                .child(desk);
        }
        if projects_overlay || inspector_overlay {
            desk = desk.child(div().absolute().inset_0().occlude());
        }
        if projects_overlay {
            desk = desk.child(self.sidebar(proj_width, true, cx));
        }
        if let Some(right) = right {
            desk = desk.child(right);
        }
        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .bg(rgb(CANVAS))
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .occlude()
            .on_action(cx.listener(|ui, _: &CloseTab, window, cx| {
                if ui
                    .workbench
                    .update(cx, |view, cx| view.dismiss_commands(window, cx))
                {
                    return;
                }
                if !ui.screen.is_empty() {
                    ui.close_screen(window, cx);
                } else if let Some(tab) = ui.workbench.read(cx).active_tab(ui.project.as_deref()) {
                    ui.workbench.update(cx, |view, cx| {
                        view.close_tab(ui.project.clone(), tab, window, cx)
                    });
                } else if ui.chat.is_some() {
                    ui.chat = None;
                    ui.sync_scope(window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_key_down(cx.listener(|ui, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "tab" {
                    let boundary = if ui.show_projects && ui.last_width <= 820. {
                        Some(ui.project_panel_focus.clone())
                    } else if ui.inspector_overlay(ui.last_width) {
                        Some(ui.inspector.read(cx).focus_handle(cx))
                    } else {
                        None
                    };
                    let backwards = event.keystroke.modifiers.shift;
                    if backwards {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    if let Some(boundary) = boundary
                        && !boundary.contains_focused(window, cx)
                    {
                        window.focus(&boundary, cx);
                        if !backwards {
                            window.focus_next(cx);
                        }
                    }
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "escape"
                    && ui
                        .workbench
                        .update(cx, |view, cx| view.dismiss_commands(window, cx))
                {
                    cx.stop_propagation();
                    return;
                }
                match event.keystroke.key.as_str() {
                    "escape" if ui.menu.is_some() => ui.close_menu(window, cx),
                    "escape" if ui.edit.is_some() => ui.close_edit(window, cx),
                    "escape" if ui.show_projects && ui.last_width <= 820. => {
                        ui.show_projects = false;
                        window.focus(&ui.projects_focus, cx);
                        cx.notify();
                    }
                    "escape" if ui.inspector_overlay(ui.last_width) => {
                        ui.show_inspector = false;
                        window.focus(&ui.inspector_focus, cx);
                        cx.notify();
                    }
                    "escape" if !ui.screen.is_empty() => ui.close_screen(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .on_mouse_move(cx.listener(|ui, event: &gpui::MouseMoveEvent, _, cx| {
                if let Some(drag) = &ui.drag {
                    let delta = f32::from(event.position.x - drag.x);
                    ui.resize_panel(
                        drag.side,
                        if drag.side == Side::Projects {
                            delta
                        } else {
                            -delta
                        },
                        drag.width,
                        false,
                    );
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|ui, event: &gpui::MouseUpEvent, _, cx| {
                    if let Some(drag) = ui.drag.take() {
                        let delta = f32::from(event.position.x - drag.x);
                        ui.resize_panel(
                            drag.side,
                            if drag.side == Side::Projects {
                                delta
                            } else {
                                -delta
                            },
                            drag.width,
                            true,
                        );
                        cx.notify();
                    }
                }),
            )
            .child(self.topbar(cx))
            .child(desk)
            .child(self.statusbar(cx))
            .children(context_menu)
            .children(edit_overlay)
            .children(terminal_overlay)
    }
}

fn project_menu(project: &Project) -> Vec<MenuEntry> {
    let id = &project.id;
    vec![
        MenuEntry {
            title: "New chat",
            icon: "plus",
            command: Command::NewProjectChat(id.clone()),
        },
        MenuEntry {
            title: "New terminal",
            icon: "square-terminal",
            command: Command::NewTerminal(id.clone()),
        },
        MenuEntry {
            title: "Project settings",
            icon: "sliders-horizontal",
            command: Command::Open(Screen::Project(id.clone())),
        },
        MenuEntry {
            title: "Reveal in Finder",
            icon: "folder-open",
            command: Command::Reveal(Some(id.clone()), String::new()),
        },
        MenuEntry {
            title: "Copy project path",
            icon: "copy",
            command: Command::Copy(project.path.to_string_lossy().into_owned()),
        },
        MenuEntry {
            title: "Remove from projects",
            icon: "archive",
            command: Command::RemoveProject(id.clone()),
        },
    ]
}

fn chat_menu(chat: &Chat) -> Vec<MenuEntry> {
    vec![
        MenuEntry {
            title: "Open chat",
            icon: "message-square",
            command: Command::OpenChat(chat.project_id.clone(), chat.id.clone()),
        },
        MenuEntry {
            title: "Rename chat…",
            icon: "pencil",
            command: Command::RenameChat(chat.id.clone(), chat.title.clone()),
        },
        MenuEntry {
            title: "Copy chat ID",
            icon: "copy",
            command: Command::Copy(chat.id.clone()),
        },
        MenuEntry {
            title: if chat.archived {
                "Restore chat"
            } else {
                "Archive chat"
            },
            icon: if chat.archived {
                "archive-restore"
            } else {
                "archive"
            },
            command: Command::ArchiveChat(chat.id.clone(), !chat.archived),
        },
    ]
}

fn drag_titlebar(event: &MouseDownEvent, window: &mut Window, _: &mut gpui::App) {
    if event.click_count == 2 {
        window.zoom_window();
    } else {
        window.start_window_move();
    }
}

fn width_key(side: Side) -> &'static str {
    match side {
        Side::Projects => "kraiven-projects-width",
        Side::Inspector => "kraiven-inspector-width",
    }
}

fn read_width(prefs: &Prefs, side: Side) -> Option<f32> {
    prefs
        .get(width_key(side))
        .and_then(|value| value.parse::<f32>().ok())
        .filter(|value| value.is_finite())
}

pub struct StartupError(pub String);

impl Render for StartupError {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(CANVAS))
            .text_color(rgb(TEXT))
            .child(
                div()
                    .w(px(480.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(20.))
                    .child(div().text_size(px(24.)).child("Could not open Kraiven"))
                    .child(div().text_color(rgb(ERROR)).child(self.0.clone()))
                    .child(
                        button("quit-app", "Quit", "Quit")
                            .bg(rgb(CONTROL))
                            .on_click(cx.listener(|_, _, _, cx| cx.quit())),
                    ),
            )
    }
}
