mod accounts;
mod projects;
mod usage;

use crate::{
    chat::input::{InputEvent, InputMode, TextInput},
    ui::*,
    workspace::{Screen, Workspace},
};
use accounts::Accounts;
use gpui::{
    Anchor, AnyElement, App, Bounds, Context, Div, ElementId, Entity, FocusHandle, Focusable,
    FontWeight, KeyDownEvent, Pixels, ScrollHandle, SharedString, Stateful, Window,
    accesskit::Role, anchored, deferred, div, point, prelude::*, px, rgb,
};
use projects::ModelCatalog;
use std::{cell::Cell, rc::Rc};
use usage::Usage;

const STRONG_LINE: u32 = 0x3c504a;
const INPUT_LINE: u32 = 0x6b8278;

pub(crate) struct Settings {
    accounts: Accounts,
    usage: Usage,
    models: ModelCatalog,
    name: Entity<TextInput>,
    archive_search: Entity<TextInput>,
    archive_page: usize,
    standalone_path: Option<String>,
    select: Option<SelectPopup>,
    select_focus: FocusHandle,
    scroll: ScrollHandle,
    focus: FocusHandle,
}

struct SelectPopup {
    id: &'static str,
    bounds: Bounds<Pixels>,
    index: usize,
    scroll: ScrollHandle,
    return_focus: Option<FocusHandle>,
}

type OptionEntry = (String, String);

impl Settings {
    pub(crate) fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            accounts: Accounts::new(cx),
            usage: Usage::new(cx),
            models: ModelCatalog::default(),
            name: cx.new(|cx| TextInput::new(InputMode::SingleLine, "", cx)),
            archive_search: cx
                .new(|cx| TextInput::new(InputMode::SingleLine, "Search archived chats", cx)),
            archive_page: 0,
            standalone_path: None,
            select: None,
            select_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
        }
    }
}

impl Workspace {
    pub(crate) fn init_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.init_accounts(window, cx);
        cx.subscribe_in(
            &self.settings.name,
            window,
            |ui, _, event, window, cx| match event {
                InputEvent::Changed => cx.notify(),
                InputEvent::Submit => ui.save_settings_name(window, cx),
                _ => {}
            },
        )
        .detach();
        cx.subscribe(&self.settings.archive_search, |ui, _, event, cx| {
            if matches!(event, InputEvent::Changed) {
                ui.settings.archive_page = 0;
                cx.notify();
            }
        })
        .detach();
        for input in [&self.settings.usage.start, &self.settings.usage.end] {
            cx.subscribe(input, |ui, _, event, cx| {
                if matches!(event, InputEvent::Changed) {
                    ui.settings.usage.clear_selection();
                    cx.notify();
                }
            })
            .detach();
        }
    }

    pub(crate) fn prepare_screen(
        &mut self,
        screen: &Screen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings.select = None;
        self.settings.scroll = ScrollHandle::new();
        self.settings.archive_page = 0;
        self.settings
            .archive_search
            .update(cx, |input, cx| input.set_value("", cx));
        window.focus(&self.settings.focus, cx);
        match screen {
            Screen::Accounts => {
                self.settings
                    .accounts
                    .name
                    .update(cx, |input, cx| input.set_value("", cx));
                self.refresh_profiles(window, cx);
            }
            Screen::Usage => {
                self.settings.usage.reset(cx);
                self.load_usage(window, cx);
            }
            Screen::Project(id) => {
                let name = self
                    .data
                    .projects
                    .iter()
                    .find(|project| &project.id == id)
                    .map(|project| project.name.clone())
                    .unwrap_or_default();
                self.settings.name.update(cx, |input, cx| {
                    input.set_label("Project name", cx);
                    input.set_value(name, cx);
                });
                self.load_settings_catalog(screen, window, cx);
            }
            Screen::Group(id) => {
                let name = self
                    .data
                    .project_groups
                    .iter()
                    .find(|group| Some(&group.id) == id.as_ref())
                    .map(|group| group.name.clone())
                    .unwrap_or_default();
                self.settings.name.update(cx, |input, cx| {
                    input.set_label("Folder name", cx);
                    input.set_value(name, cx);
                });
                if id.is_none() {
                    window.focus(&self.settings.name.focus_handle(cx), cx);
                }
                self.load_settings_catalog(screen, window, cx);
            }
            Screen::Archives(None) if self.settings.standalone_path.is_none() => {
                let state = self.state.clone();
                self.run(
                    window,
                    cx,
                    async move { kraiven_core::standalone_folder(&state).await },
                    |ui, path, _, cx| {
                        ui.settings.standalone_path = Some(path.to_string_lossy().into_owned());
                        cx.notify();
                    },
                );
            }
            Screen::Archives(_) => {}
        }
    }

    pub(crate) fn render_screen(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, body, width, padding) = match self.screen.last() {
            Some(Screen::Accounts) => ("accounts-page", self.render_accounts(cx), 740., 26.),
            Some(Screen::Usage) => ("usage-page", self.render_usage(cx), 1120., 28.),
            Some(Screen::Project(id)) => (
                "project-settings-page",
                self.render_project_settings(id, cx),
                740.,
                26.,
            ),
            Some(Screen::Group(id)) => (
                "project-group-page",
                self.render_group_settings(id.as_deref(), cx),
                740.,
                26.,
            ),
            Some(Screen::Archives(id)) => (
                "archives-page",
                self.render_archive_settings(id.as_deref(), cx),
                740.,
                26.,
            ),
            None => return div().into_any_element(),
        };
        div()
            .id(id)
            .track_focus(&self.settings.focus)
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.settings.scroll)
            .child(
                div()
                    .w_full()
                    .max_w(px(width))
                    .mx_auto()
                    .px(px(padding))
                    .py(px(32.))
                    .child(body),
            )
            .into_any_element()
    }

    fn close_settings_select(
        &mut self,
        restore: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(menu) = self.settings.select.take() {
            if restore && let Some(focus) = menu.return_focus {
                window.focus(&focus, cx);
            }
            cx.notify();
        }
    }

    fn settings_select(
        &self,
        id: &'static str,
        label: &'static str,
        value: &str,
        options: Vec<OptionEntry>,
        disabled: bool,
        cx: &mut Context<Self>,
        pick: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        let initial = options
            .iter()
            .position(|(key, _)| key == value)
            .unwrap_or_default();
        let selection = options
            .get(initial)
            .map(|(_, label)| label.clone())
            .unwrap_or_default();
        let open = self
            .settings
            .select
            .as_ref()
            .filter(|menu| menu.id == id && !disabled);
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let trigger = button_base(
            id,
            label,
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(div().truncate().child(selection.clone()))
                .child(icon("chevron-down", 14., MUTED)),
        )
        .role(Role::ComboBox)
        .aria_value(selection)
        .aria_expanded(open.is_some())
        .w_full()
        .bg(rgb(CONTROL))
        .border_1()
        .border_color(rgb(INPUT_LINE))
        .rounded(px(6.))
        .hover(|style| style.border_color(rgb(ACCENT)))
        .when(disabled, disabled_control);
        let trigger = if disabled {
            trigger
        } else {
            let bounds = bounds.clone();
            trigger.on_click(cx.listener(move |ui, _, window, cx| {
                if ui
                    .settings
                    .select
                    .as_ref()
                    .is_some_and(|menu| menu.id == id)
                {
                    ui.close_settings_select(true, window, cx);
                } else {
                    ui.settings.select = Some(SelectPopup {
                        id,
                        bounds: bounds.get(),
                        index: initial,
                        scroll: ScrollHandle::new(),
                        return_focus: window.focused(cx),
                    });
                    window.focus(&ui.settings.select_focus, cx);
                    cx.notify();
                }
            }))
        };

        div()
            .min_w_0()
            .relative()
            .on_children_prepainted(move |children, _, _| {
                if let Some(first) = children.first() {
                    bounds.set(*first);
                }
            })
            .child(trigger)
            .when_some(open, |el, menu| {
                let menu_bounds = menu.bounds;
                let index = menu.index;
                let count = options.len();
                let key_options = options.clone();
                let key_pick = pick.clone();
                let key_current = value.to_owned();
                let popup = div()
                    .id("settings-select-menu")
                    .track_focus(&self.settings.select_focus)
                    .role(Role::ListBox)
                    .aria_label(label)
                    .occlude()
                    .on_mouse_down_out(cx.listener(
                        move |ui, event: &gpui::MouseDownEvent, window, cx| {
                            if !menu_bounds.contains(&event.position) {
                                ui.close_settings_select(false, window, cx);
                            }
                        },
                    ))
                    .on_key_down(cx.listener(move |ui, event: &KeyDownEvent, window, cx| {
                        match event.keystroke.key.as_str() {
                            "escape" => ui.close_settings_select(true, window, cx),
                            "tab" => {
                                ui.close_settings_select(true, window, cx);
                                return;
                            }
                            "up" | "down" | "home" | "end" => {
                                if let Some(menu) = &mut ui.settings.select {
                                    let last = count.saturating_sub(1);
                                    menu.index = match event.keystroke.key.as_str() {
                                        "up" => menu.index.saturating_sub(1),
                                        "down" => (menu.index + 1).min(last),
                                        "home" => 0,
                                        _ => last,
                                    };
                                    menu.scroll.scroll_to_item(menu.index);
                                    cx.notify();
                                }
                            }
                            "enter" | "space" => {
                                if let Some(value) = ui
                                    .settings
                                    .select
                                    .as_ref()
                                    .and_then(|menu| key_options.get(menu.index))
                                    .map(|(value, _)| value.clone())
                                {
                                    ui.close_settings_select(true, window, cx);
                                    if value != key_current {
                                        key_pick(ui, value, window, cx);
                                    }
                                }
                            }
                            _ => return,
                        }
                        cx.stop_propagation();
                    }))
                    .w(menu_bounds.size.width.max(px(150.)))
                    .max_w(px(360.))
                    .max_h(px(260.))
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(STRONG_LINE))
                    .rounded(px(7.))
                    .shadow_lg()
                    .p(px(4.))
                    .overflow_y_scroll()
                    .track_scroll(&menu.scroll)
                    .children(options.into_iter().enumerate().map(|(i, (key, name))| {
                        let pick = pick.clone();
                        let selected = key == value;
                        button(
                            ("settings-select-option", i),
                            name.clone(),
                            div().min_w_0().truncate().child(name),
                        )
                        .role(Role::ListBoxOption)
                        .aria_selected(selected)
                        .tab_stop(false)
                        .w_full()
                        .justify_start()
                        .h(px(28.))
                        .when(i == index, |el| {
                            el.bg(rgb(SELECTED)).text_color(rgb(ACCENT))
                        })
                        .on_click(cx.listener(move |ui, _, window, cx| {
                            ui.close_settings_select(true, window, cx);
                            if !selected {
                                pick(ui, key.clone(), window, cx);
                            }
                        }))
                    }));
                el.child(
                    deferred(
                        anchored()
                            .attach(menu_bounds, Anchor::BottomLeft)
                            .offset(point(px(0.), px(4.)))
                            .snap_to_window_with_margin(px(6.))
                            .child(popup),
                    )
                    .with_priority(2),
                )
            })
    }

    fn apply_settings_change(&mut self, result: kraiven_core::Result<()>, cx: &mut Context<Self>) {
        match result {
            Ok(()) => self.refresh(cx),
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }
}

fn heading(title: impl Into<SharedString>, description: Option<SharedString>) -> Div {
    div()
        .child(
            div()
                .id("settings-heading")
                .role(Role::Heading)
                .text_size(px(28.))
                .line_height(px(32.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .when_some(description, |el, body| {
            el.child(
                div()
                    .mt(px(8.))
                    .text_size(px(14.))
                    .line_height(px(21.))
                    .text_color(rgb(MUTED))
                    .child(body),
            )
        })
}

fn label(value: &'static str) -> Div {
    div()
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(value)
}

fn note(value: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(rgb(MUTED))
        .child(value.into())
}

fn input_field(input: &Entity<TextInput>, title: &'static str, cx: &App) -> Stateful<Div> {
    let focus = input.focus_handle(cx);
    div()
        .id(title)
        .aria_label(title)
        .flex()
        .items_center()
        .h(px(30.))
        .px(px(7.))
        .min_w_0()
        .bg(rgb(CONTROL))
        .border_1()
        .border_color(rgb(INPUT_LINE))
        .rounded(px(6.))
        .hover(|style| style.border_color(rgb(ACCENT)))
        .on_click(move |_, window, cx| window.focus(&focus, cx))
        .child(input.clone())
}

fn action_button(
    id: impl Into<ElementId>,
    title: &'static str,
    image: Option<&str>,
    primary: bool,
) -> Stateful<Div> {
    let ink = if primary { 0x122a22 } else { TEXT };
    button_base(
        id,
        title,
        div()
            .flex()
            .items_center()
            .gap(px(7.))
            .when_some(image, |el, name| el.child(icon(name, 15., ink)))
            .child(title),
    )
    .h(px(34.))
    .px(px(10.))
    .font_weight(FontWeight::SEMIBOLD)
    .bg(rgb(if primary { ACCENT } else { CONTROL }))
    .text_color(rgb(ink))
    .border_1()
    .border_color(rgb(if primary { ACCENT } else { STRONG_LINE }))
    .hover(move |el| el.bg(rgb(if primary { 0xb7ebd7 } else { HOVER })))
}

fn disabled_control(el: Stateful<Div>) -> Stateful<Div> {
    el.opacity(0.53).cursor_default().tab_stop(false)
}

fn field_value(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}
