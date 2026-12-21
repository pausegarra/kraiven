use std::collections::HashMap;

use gpui::{
    Anchor, AnyElement, Context, Entity, FocusHandle, Focusable, KeyDownEvent, PromptButton,
    PromptLevel, Role, SharedString, Subscription, Window, anchored, deferred, div, prelude::*, px,
    rgb, rgba,
};
use kraiven_core::terminal::SavedCommand;
use serde::{Deserialize, Serialize};

use super::{Workbench, work_button};
use crate::{
    chat::input::{InputEvent, InputMode, TextInput},
    ui::{ACCENT, CONTROL, ERROR, HOVER, LINE, MUTED, PANEL, TEXT, icon},
};

pub(super) const PREF_KEY: &str = "kraiven-quick-commands";

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct QuickCommand {
    pub(super) id: String,
    pub(super) name: String,
    command: String,
    directory: String,
    project_id: Option<String>,
}

impl QuickCommand {
    pub(super) fn run(&self) -> SavedCommand {
        SavedCommand {
            command: self.command.clone(),
            directory: self.directory.clone(),
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub(super) struct SavedCommands {
    #[serde(default)]
    commands: Vec<QuickCommand>,
    #[serde(default)]
    recent: HashMap<String, String>,
}

pub(super) struct CommandEditor {
    id: String,
    project_id: String,
    editing: bool,
    global: bool,
    name: Entity<TextInput>,
    command: Entity<TextInput>,
    directory: Entity<TextInput>,
    error: Option<String>,
    _submit: [Subscription; 2],
}

impl Workbench {
    pub fn dismiss_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.command_editor.is_some() {
            self.close_command_editor(window, cx);
        } else if self.command_menu.is_some() {
            self.close_command_menu(window, cx);
        } else {
            return false;
        }
        true
    }

    pub fn quick_commands(
        &mut self,
        project_id: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let visible = self
            .commands
            .commands
            .iter()
            .filter(|item| item.project_id.as_ref().is_none_or(|id| id == &project_id))
            .cloned()
            .collect::<Vec<_>>();
        let recent = if visible.len() == 1 {
            visible.first()
        } else {
            self.commands
                .recent
                .get(&project_id)
                .and_then(|id| visible.iter().find(|item| &item.id == id))
        }
        .cloned();
        let play_label = recent
            .as_ref()
            .map(|command| format!("Run {}", command.name))
            .unwrap_or_else(|| "Choose a quick command".into());
        let play_project = project_id.clone();
        let choose_project = project_id.clone();
        let open = self.command_menu.as_ref() == Some(&project_id);
        let trigger = self
            .command_trigger
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let menu = self
            .command_menu_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        div()
            .relative()
            .flex()
            .items_center()
            .flex_shrink_0()
            .child(
                work_button("quick-command-play", play_label)
                    .child(icon("play", 14., ACCENT))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(command) = &recent {
                            this.run_saved(play_project.clone(), command.clone(), window, cx);
                        } else if open {
                            this.close_command_menu(window, cx);
                        } else {
                            this.show_command_menu(play_project.clone(), window, cx);
                        }
                    })),
            )
            .child(
                work_button("quick-command-picker-trigger", "Quick commands")
                    .track_focus(&trigger)
                    .child(icon("chevron-down", 13., MUTED))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if open {
                            this.close_command_menu(window, cx);
                        } else {
                            this.show_command_menu(choose_project.clone(), window, cx);
                        }
                    })),
            )
            .when(open, |el| {
                el.child(
                    div().absolute().right_0().top_full().mt(px(5.)).child(
                        deferred(
                            anchored()
                                .anchor(Anchor::TopRight)
                                .snap_to_window_with_margin(px(8.))
                                .child(self.command_picker(project_id, visible, menu, cx)),
                        )
                        .priority(2),
                    ),
                )
            })
            .into_any_element()
    }

    fn show_command_menu(
        &mut self,
        project_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.command_menu = Some(project_id);
        if let Some(focus) = self.command_menu_focus.clone() {
            focus.focus(window, cx);
            window.on_next_frame(move |window, cx| {
                if focus.is_focused(window) {
                    window.focus_next(cx);
                }
            });
        }
        cx.notify();
    }

    fn close_command_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.command_menu = None;
        if let Some(focus) = &self.command_trigger {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn command_picker(
        &self,
        project_id: String,
        commands: Vec<QuickCommand>,
        focus: FocusHandle,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let commands = commands
            .into_iter()
            .map(|command| {
                let run = command.clone();
                let run_project = project_id.clone();
                let edit = command.clone();
                let edit_project = project_id.clone();
                let delete = command.clone();
                let metadata = format!(
                    "{}{}",
                    if command.project_id.is_none() {
                        "Global · "
                    } else {
                        ""
                    },
                    if command.directory.is_empty() {
                        "."
                    } else {
                        &command.directory
                    }
                );
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        work_button(
                            SharedString::from(format!("run-quick-command-{}", command.id)),
                            format!("Run {}", command.name),
                        )
                        .min_h(px(39.))
                        .justify_start()
                        .min_w_0()
                        .flex_1()
                        .gap_2()
                        .child(icon("play", 14., ACCENT))
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .items_start()
                                .child(
                                    div()
                                        .w_full()
                                        .text_ellipsis()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(command.name.clone()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_ellipsis()
                                        .text_size(px(11.))
                                        .text_color(rgb(MUTED))
                                        .child(metadata),
                                ),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.run_saved(run_project.clone(), run.clone(), window, cx);
                            },
                        )),
                    )
                    .child(
                        work_button(
                            SharedString::from(format!("edit-quick-command-{}", command.id)),
                            format!("Edit {}", command.name),
                        )
                        .h(px(32.))
                        .w(px(32.))
                        .child(icon("pencil", 14., MUTED))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.edit_command(
                                    edit_project.clone(),
                                    Some(edit.clone()),
                                    window,
                                    cx,
                                );
                            },
                        )),
                    )
                    .child(
                        work_button(
                            SharedString::from(format!("delete-quick-command-{}", command.id)),
                            format!("Delete {}", command.name),
                        )
                        .h(px(32.))
                        .w(px(32.))
                        .child(icon("trash2", 14., MUTED))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.delete_command(delete.clone(), window, cx);
                            },
                        )),
                    )
            })
            .collect::<Vec<_>>();
        div()
            .id("quick-command-picker")
            .role(Role::Group)
            .aria_label("Quick commands")
            .track_focus(&focus)
            .tab_group()
            .flex()
            .flex_col()
            .w(px(320.))
            .max_h(px(440.))
            .overflow_y_scroll()
            .p(px(5.))
            .border_1()
            .border_color(rgb(LINE))
            .rounded(px(9.))
            .bg(rgb(PANEL))
            .text_color(rgb(TEXT))
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.command_menu = None;
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.close_command_menu(window, cx);
                    cx.stop_propagation();
                } else if event.keystroke.key == "down" {
                    window.focus_next(cx);
                    cx.stop_propagation();
                } else if event.keystroke.key == "up" {
                    window.focus_prev(cx);
                    cx.stop_propagation();
                }
            }))
            .children(commands)
            .child(
                work_button("add-quick-command", "Add command")
                    .min_h(px(32.))
                    .justify_start()
                    .child(icon("plus", 15., MUTED))
                    .child("Add command")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_command(project_id.clone(), None, window, cx);
                    })),
            )
    }

    fn persist_commands(&mut self, commands: SavedCommands) -> Result<(), String> {
        self.prefs.set(
            PREF_KEY,
            serde_json::to_string(&commands).map_err(|error| error.to_string())?,
        )?;
        self.commands = commands;
        Ok(())
    }

    fn run_saved(
        &mut self,
        project_id: String,
        command: QuickCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.command_menu = None;
        let mut next = self.commands.clone();
        next.recent.insert(project_id.clone(), command.id.clone());
        self.command_error = self.persist_commands(next).err();
        self.open_terminal(project_id, Some(command), window, cx);
    }

    fn edit_command(
        &mut self,
        project_id: String,
        command: Option<QuickCommand>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.command_menu = None;
        let editing = command.is_some();
        let command = command.unwrap_or_else(|| QuickCommand {
            id: uuid::Uuid::new_v4().to_string(),
            name: String::new(),
            command: String::new(),
            directory: String::new(),
            project_id: Some(project_id.clone()),
        });
        let name = cx.new(|cx| {
            let mut input = TextInput::new(InputMode::SingleLine, "Start frontend", cx);
            input.set_label("Name", cx);
            input.set_value(command.name, cx);
            input
        });
        let script = cx.new(|cx| {
            let mut input = TextInput::new(InputMode::Multiline, "npm run dev", cx);
            input.set_label("Command", cx);
            input.set_value(command.command, cx);
            input
        });
        let directory = cx.new(|cx| {
            let mut input = TextInput::new(InputMode::SingleLine, "./app", cx);
            input.set_label("Working directory", cx);
            input.set_value(command.directory, cx);
            input
        });
        let submit = [&name, &directory].map(|input| {
            cx.subscribe_in(input, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::Submit) {
                    this.save_command(window, cx);
                }
            })
        });
        name.read(cx).focus_handle(cx).focus(window, cx);
        self.command_editor = Some(CommandEditor {
            id: command.id,
            project_id,
            editing,
            global: command.project_id.is_none(),
            name,
            command: script,
            directory,
            error: None,
            _submit: submit,
        });
        cx.notify();
    }

    fn close_command_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.command_editor = None;
        if let Some(focus) = &self.command_trigger {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn save_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.command_editor else {
            return;
        };
        let name = editor.name.read(cx).value().trim().to_owned();
        let command = editor.command.read(cx).value().to_owned();
        let directory = editor.directory.read(cx).value().trim().to_owned();
        let id = editor.id.clone();
        let project_id = (!editor.global).then(|| editor.project_id.clone());
        let result = if name.is_empty() || command.trim().is_empty() {
            Err("Enter a name and a command.".into())
        } else if let Some(error) = invalid_directory(&directory) {
            Err(error.to_owned())
        } else {
            let mut next = self.commands.clone();
            let command = QuickCommand {
                id,
                name,
                command,
                directory,
                project_id,
            };
            if let Some(saved) = next
                .commands
                .iter_mut()
                .find(|saved| saved.id == command.id)
            {
                *saved = command;
            } else {
                next.commands.push(command);
            }
            self.persist_commands(next)
        };
        match result {
            Ok(()) => self.close_command_editor(window, cx),
            Err(error) => {
                if let Some(editor) = &mut self.command_editor {
                    editor.error = Some(error);
                }
                cx.notify();
            }
        }
    }

    fn delete_command(
        &mut self,
        command: QuickCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let question = format!("Remove “{}” from your quick commands?", command.name);
        self.close_command_menu(window, cx);
        let prompt = window.prompt(
            PromptLevel::Warning,
            "Delete command",
            Some(&question),
            &[PromptButton::ok("Delete"), PromptButton::cancel("Cancel")],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if prompt.await == Ok(0) {
                this.update(cx, |this, cx| {
                    let mut next = this.commands.clone();
                    next.commands.retain(|entry| entry.id != command.id);
                    next.recent.retain(|_, id| *id != command.id);
                    this.command_error = this.persist_commands(next).err();
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    pub fn overlay(&self, _window: &mut Window, cx: &Context<Self>) -> Option<AnyElement> {
        let editor = self.command_editor.as_ref()?;
        let title = if editor.editing {
            "Edit command"
        } else {
            "Add command"
        };
        let fields = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(field("Name", editor.name.clone(), 32.))
            .child(field("Command", editor.command.clone(), 67.))
            .child(
                field("Working directory", editor.directory.clone(), 32.).child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child("Relative to the project. Leave blank to use the project root."),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child("Scope"))
                    .child(div().flex().items_center().gap_1().children(
                        [("This project", false), ("Global", true)].map(|(label, global)| {
                            work_button(
                                SharedString::from(format!("quick-command-scope-{label}")),
                                label,
                            )
                            .flex_1()
                            .border_1()
                            .border_color(rgb(if editor.global == global {
                                ACCENT
                            } else {
                                LINE
                            }))
                            .bg(rgb(if editor.global == global {
                                HOVER
                            } else {
                                CONTROL
                            }))
                            .child(label)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(editor) = &mut this.command_editor {
                                        editor.global = global;
                                    }
                                    cx.notify();
                                },
                            ))
                        }),
                    )),
            )
            .when_some(editor.error.clone(), |el, error| {
                el.child(
                    div()
                        .id("quick-command-error")
                        .role(Role::Alert)
                        .text_color(rgb(ERROR))
                        .child(error),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        work_button("cancel-quick-command", "Cancel")
                            .h(px(34.))
                            .px_3()
                            .bg(rgb(CONTROL))
                            .child("Cancel")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_command_editor(window, cx)
                            })),
                    )
                    .child(
                        crate::ui::button_with_hover(
                            "save-quick-command",
                            "Save command",
                            "Save command",
                            0xb7ebd7,
                        )
                        .h(px(34.))
                        .px_3()
                        .bg(rgb(ACCENT))
                        .text_color(rgb(0x122a22))
                        .on_click(cx.listener(|this, _, window, cx| this.save_command(window, cx))),
                    ),
            );
        Some(
            deferred(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgba(0x00000077))
                    .occlude()
                    .child(
                        div()
                            .id("quick-command-editor")
                            .role(Role::Dialog)
                            .aria_label(title)
                            .w(px(440.))
                            .max_w_full()
                            .p(px(20.))
                            .bg(rgb(PANEL))
                            .text_color(rgb(TEXT))
                            .border_1()
                            .border_color(rgb(LINE))
                            .rounded(px(12.))
                            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                                if event.keystroke.key == "escape" {
                                    this.close_command_editor(window, cx);
                                    cx.stop_propagation();
                                } else if event.keystroke.key == "enter"
                                    && event.keystroke.modifiers.platform
                                {
                                    this.save_command(window, cx);
                                    cx.stop_propagation();
                                }
                            }))
                            .child(fields),
                    ),
            )
            .priority(5)
            .into_any_element(),
        )
    }
}

fn field(label: &'static str, input: Entity<TextInput>, height: f32) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(label))
        .child(
            div()
                .id(SharedString::from(format!("command-field-{label}")))
                .role(Role::Group)
                .aria_label(label)
                .min_h(px(height))
                .flex()
                .flex_col()
                .justify_center()
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(LINE))
                .bg(rgb(CONTROL))
                .px(px(9.))
                .py(px(6.))
                .child(input),
        )
}

fn invalid_directory(directory: &str) -> Option<&'static str> {
    let bytes = directory.as_bytes();
    let drive_path =
        matches!(bytes, [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic());
    if directory.starts_with('/') || directory.starts_with("\\\\") || drive_path {
        return Some("Enter a path relative to the project, such as ./app.");
    }
    let mut depth = 0;
    for part in directory.split('/') {
        match part {
            "" | "." => {}
            ".." if depth == 0 => return Some("Working directory must be inside the project."),
            ".." => depth -= 1,
            _ => depth += 1,
        }
    }
    None
}
