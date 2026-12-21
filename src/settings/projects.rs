use super::*;
use crate::{
    chat::ChatActivity,
    workspace::{Command, MenuEntry},
};
use kraiven_core::{
    self as core,
    codex::Action,
    store::{Chat, Project, ProjectGroup},
};
use serde::Deserialize;
use std::collections::HashMap;

const INHERIT: &str = "__inherit__";
const CHATS_PER_PAGE: usize = 12;

#[derive(Default)]
pub(super) struct ModelCatalog {
    serial: u64,
    entries: HashMap<String, CatalogEntry>,
}

struct CatalogEntry {
    serial: u64,
    models: Option<Result<Vec<Model>, String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Model {
    model: String,
    display_name: String,
    #[serde(default)]
    is_default: bool,
    #[serde(default)]
    supported_reasoning_efforts: Vec<Effort>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Effort {
    reasoning_effort: String,
}

struct ModelDefaults {
    model: Option<String>,
    effort: Option<String>,
    inherit_model: bool,
    inherit_effort: bool,
}

impl From<&Project> for ModelDefaults {
    fn from(project: &Project) -> Self {
        Self {
            model: project.default_model.clone(),
            effort: project.default_effort.clone(),
            inherit_model: project
                .inherit_model
                .unwrap_or(project.default_model.is_none()),
            inherit_effort: project
                .inherit_effort
                .unwrap_or(project.default_effort.is_none()),
        }
    }
}

impl From<&ProjectGroup> for ModelDefaults {
    fn from(group: &ProjectGroup) -> Self {
        Self {
            model: group.default_model.clone(),
            effort: group.default_effort.clone(),
            inherit_model: false,
            inherit_effort: false,
        }
    }
}

#[derive(Clone)]
enum Target {
    Project(String),
    Group(String),
}

impl Workspace {
    pub(super) fn invalidate_settings_catalog(&mut self, account: &str) {
        self.settings.models.entries.remove(account);
    }

    pub(super) fn refresh_catalog_for_screen(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(screen) = self.screen.last().cloned() {
            self.load_settings_catalog(&screen, window, cx);
        }
    }

    pub(super) fn load_settings_catalog(
        &mut self,
        screen: &Screen,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let target = match screen {
            Screen::Project(id) => Target::Project(id.clone()),
            Screen::Group(Some(id)) => Target::Group(id.clone()),
            _ => return,
        };
        let Some(id) = self.settings_account(&target).map(str::to_owned) else {
            return;
        };
        if !self.profile_online(&id) || self.settings.models.entries.contains_key(&id) {
            return;
        }
        let catalog = &mut self.settings.models;
        catalog.serial += 1;
        let serial = catalog.serial;
        catalog.entries.insert(
            id.clone(),
            CatalogEntry {
                serial,
                models: None,
            },
        );
        let state = self.state.clone();
        self.run(
            window,
            cx,
            async move {
                let result = core::codex_action(
                    &state,
                    Action::Models {
                        account_id: id.clone(),
                    },
                )
                .await
                .and_then(|mut value| {
                    serde_json::from_value::<Vec<Model>>(value["data"].take())
                        .map_err(|error| error.to_string())
                });
                Ok((id, result))
            },
            move |ui, (id, models), _, cx| {
                if let Some(entry) = ui
                    .settings
                    .models
                    .entries
                    .get_mut(&id)
                    .filter(|entry| entry.serial == serial)
                {
                    entry.models = Some(models);
                    cx.notify();
                }
            },
        );
    }

    fn settings_account(&self, target: &Target) -> Option<&str> {
        let account = match target {
            Target::Project(id) => self
                .data
                .projects
                .iter()
                .find(|project| &project.id == id)
                .and_then(|project| {
                    if inherits_account(project) {
                        self.parent_group(project)
                            .and_then(|group| group.default_account.as_deref())
                    } else {
                        project.default_account.as_deref()
                    }
                }),
            Target::Group(id) => self
                .data
                .project_groups
                .iter()
                .find(|group| &group.id == id)
                .and_then(|group| group.default_account.as_deref()),
        };
        account.or_else(|| {
            self.data
                .accounts
                .iter()
                .find(|account| self.profile_online(&account.id))
                .or_else(|| self.data.accounts.first())
                .map(|account| account.id.as_str())
        })
    }

    fn profile_online(&self, id: &str) -> bool {
        self.settings
            .accounts
            .profiles
            .get(id)
            .is_some_and(|status| status.account.is_some())
    }

    fn parent_group(&self, project: &Project) -> Option<&ProjectGroup> {
        self.data
            .project_groups
            .iter()
            .find(|group| Some(&group.id) == project.group_id.as_ref())
    }

    pub(super) fn save_settings_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.settings.name.read(cx).value().trim().to_owned();
        if name.is_empty() || name.chars().count() > 100 {
            return;
        }
        match self.screen.last().cloned() {
            Some(Screen::Project(id)) => {
                if self
                    .data
                    .projects
                    .iter()
                    .any(|project| project.id == id && project.name == name)
                {
                    return;
                }
                let result = core::rename_project(&self.state, id, name);
                self.apply_settings_change(result, cx);
            }
            Some(Screen::Group(Some(id))) => {
                if self
                    .data
                    .project_groups
                    .iter()
                    .any(|group| group.id == id && group.name == name)
                {
                    return;
                }
                let result = core::rename_project_group(&self.state, id, name).map(|_| ());
                self.apply_settings_change(result, cx);
            }
            Some(Screen::Group(None)) => match core::create_project_group(&self.state, name) {
                Ok(group) => {
                    let screen = Screen::Group(Some(group.id));
                    if let Some(current) = self.screen.last_mut() {
                        *current = screen.clone();
                    }
                    self.refresh(cx);
                    self.prepare_screen(&screen, window, cx);
                }
                Err(error) => self.apply_settings_change(Err(error), cx),
            },
            _ => {}
        }
    }

    fn settings_name_field(
        &self,
        field: &'static str,
        action: &'static str,
        saved: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = self.settings.name.read(cx).value().trim();
        let valid = !name.is_empty() && name.chars().count() <= 100 && Some(name) != saved;
        let save = action_button("save-settings-name", action, None, false);
        let save = if valid {
            save.on_click(cx.listener(|ui, _, window, cx| ui.save_settings_name(window, cx)))
        } else {
            disabled_control(save)
        };
        div()
            .pt(px(41.))
            .pb(px(18.))
            .mb(px(3.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(label(field).mb(px(6.)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        input_field(&self.settings.name, field, cx)
                            .flex_1()
                            .min_w(px(130.))
                            .max_w(px(280.)),
                    )
                    .child(save),
            )
    }

    pub(super) fn render_project_settings(&self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let Some(project) = self
            .data
            .projects
            .iter()
            .find(|project| project.id == id && !project.archived)
        else {
            return note("Project not found.").into_any_element();
        };
        let parent = self.parent_group(project);
        let target = Target::Project(id.to_owned());
        let project_id = project.id.clone();
        let busy = self.conversation.read(cx).project_busy(id);
        let remove = action_button("remove-project", "Remove from projects", None, false);
        let remove = if busy {
            disabled_control(remove)
        } else {
            remove.on_click(cx.listener(move |ui, _, window, cx| {
                ui.remove_settings_project(&project_id, window, cx)
            }))
        };
        heading(project.name.clone(), None)
            .child(path_label(project.path.to_string_lossy().into_owned()))
            .child(self.settings_name_field("Project name", "Save name", Some(&project.name), cx))
            .child(self.render_default_account(
                &target,
                project.default_account.as_deref(),
                parent.is_some(),
                inherits_account(project),
                cx,
            ))
            .when(!self.data.project_groups.is_empty(), |el| {
                el.child(self.render_project_group_picker(project, cx))
            })
            .child(self.render_model_defaults(&target, ModelDefaults::from(project), parent, cx))
            .child(self.archived_chats(Some(id), cx))
            .child(
                div()
                    .mt(px(22.))
                    .pt(px(14.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(div().flex().child(remove))
                    .child(note("Add the folder again to restore its chats.").mt(px(7.))),
            )
            .into_any_element()
    }

    pub(super) fn render_group_settings(
        &self,
        id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = id.and_then(|id| self.data.project_groups.iter().find(|group| group.id == id));
        if id.is_some() && group.is_none() {
            return note("Project folder not found.").into_any_element();
        }
        let name = group.map(|group| group.name.as_str());
        heading(name.unwrap_or("New project folder").to_owned(), None)
            .child(self.settings_name_field(
                "Folder name",
                if group.is_some() {
                    "Save name"
                } else {
                    "Create folder"
                },
                name,
                cx,
            ))
            .when_some(group, |el, group| {
                let target = Target::Group(group.id.clone());
                let add_to = group.id.clone();
                let remove = group.id.clone();
                el.child(self.render_default_account(
                    &target,
                    group.default_account.as_deref(),
                    false,
                    false,
                    cx,
                ))
                .child(self.render_model_defaults(&target, ModelDefaults::from(group), None, cx))
                .child(
                    div()
                        .mt(px(22.))
                        .pt(px(14.))
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(7.))
                                .child(
                                    action_button(
                                        "add-project-to-group",
                                        "Add project",
                                        None,
                                        false,
                                    )
                                    .on_click(cx.listener(
                                        move |ui, _, window, cx| {
                                            ui.add_project(Some(add_to.clone()), window, cx)
                                        },
                                    )),
                                )
                                .child(
                                    action_button(
                                        "remove-project-group",
                                        "Remove folder",
                                        None,
                                        false,
                                    )
                                    .on_click(cx.listener(
                                        move |ui, _, window, cx| {
                                            ui.remove_settings_group(&remove, window, cx)
                                        },
                                    )),
                                ),
                        )
                        .child(
                            note("Removing this folder moves its projects back to the main list.")
                                .mt(px(7.)),
                        ),
                )
            })
            .into_any_element()
    }

    fn remove_settings_project(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.conversation.read(cx).project_busy(id) {
            return;
        }
        match core::archive_project(&self.state, id.to_owned()) {
            Ok(()) => {
                self.dismiss_settings_screens(&Screen::Project(id.to_owned()), window, cx);
                self.project_removed(id, window, cx);
            }
            Err(error) => self.apply_settings_change(Err(error), cx),
        }
    }

    fn remove_settings_group(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match core::remove_project_group(&self.state, id.to_owned()) {
            Ok(()) => {
                self.expand_group(id);
                self.refresh(cx);
                self.dismiss_settings_screens(&Screen::Group(Some(id.to_owned())), window, cx);
            }
            Err(error) => self.apply_settings_change(Err(error), cx),
        }
    }

    fn dismiss_settings_screens(
        &mut self,
        target: &Screen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let top = self.screen.pop();
        self.screen.retain(|entry| entry != target);
        if let Some(screen) = top {
            let closing = &screen == target;
            self.screen.push(screen);
            if closing {
                self.close_screen(window, cx);
            }
        }
        cx.notify();
    }

    fn render_default_account(
        &self,
        target: &Target,
        saved: Option<&str>,
        parent: bool,
        inheriting: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut options = inherit_option(parent);
        options.push((String::new(), "Workspace default".into()));
        options.extend(
            self.data
                .accounts
                .iter()
                .map(|account| (account.id.clone(), account.label.clone())),
        );
        let value = if parent && inheriting {
            INHERIT
        } else {
            saved.unwrap_or("")
        };
        let target = target.clone();
        div()
            .mt(px(22.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(label("Default account"))
            .child(
                self.settings_select(
                    "default-account",
                    "Default account",
                    value,
                    options,
                    false,
                    cx,
                    move |ui, value, window, cx| {
                        ui.save_default_account(&target, &value, window, cx)
                    },
                )
                .max_w(px(300.)),
            )
    }

    fn save_default_account(
        &mut self,
        target: &Target,
        value: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let account = field_value(value);
        let result = match target {
            Target::Project(id) => {
                core::set_default_account(&self.state, id.clone(), account, value == INHERIT)
                    .map(|_| ())
            }
            Target::Group(id) => {
                core::set_project_group_default_account(&self.state, id.clone(), account)
                    .map(|_| ())
            }
        };
        let saved = result.is_ok();
        self.apply_settings_change(result, cx);
        if saved {
            self.conversation.update(cx, |chat, cx| match target {
                Target::Project(id) => chat.account_default_changed(Some(id), None, cx),
                Target::Group(id) => chat.account_default_changed(None, Some(id), cx),
            });
            self.refresh_catalog_for_screen(window, cx);
        }
    }

    fn render_project_group_picker(&self, project: &Project, cx: &mut Context<Self>) -> Div {
        let options = std::iter::once((String::new(), "No folder".to_owned()))
            .chain(
                self.data
                    .project_groups
                    .iter()
                    .map(|group| (group.id.clone(), group.name.clone())),
            )
            .collect();
        let group = self
            .parent_group(project)
            .map_or("", |group| group.id.as_str());
        let project_id = project.id.clone();
        div()
            .mt(px(22.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(label("Project folder"))
            .child(
                self.settings_select(
                    "project-folder",
                    "Project folder",
                    group,
                    options,
                    false,
                    cx,
                    move |ui, value, window, cx| {
                        let group = field_value(&value);
                        let result =
                            core::move_project(&ui.state, project_id.clone(), group.clone())
                                .map(|_| ());
                        if result.is_ok()
                            && let Some(id) = group
                        {
                            ui.expand_group(&id);
                        }
                        ui.apply_settings_change(result, cx);
                        ui.refresh_catalog_for_screen(window, cx);
                    },
                )
                .max_w(px(300.)),
            )
    }

    fn render_model_defaults(
        &self,
        target: &Target,
        defaults: ModelDefaults,
        parent: Option<&ProjectGroup>,
        cx: &mut Context<Self>,
    ) -> Div {
        let account_id = self.settings_account(target);
        let online = account_id.is_some_and(|id| self.profile_online(id));
        let catalog = account_id
            .and_then(|id| self.settings.models.entries.get(id))
            .and_then(|entry| entry.models.as_ref());
        let models = catalog
            .and_then(|result| result.as_ref().ok())
            .map(Vec::as_slice);
        let available = models.unwrap_or_default();
        let model = if defaults.inherit_model {
            parent.and_then(|group| group.default_model.as_deref())
        } else {
            defaults.model.as_deref()
        };
        let effort = if defaults.inherit_effort {
            parent.and_then(|group| group.default_effort.as_deref())
        } else {
            defaults.effort.as_deref()
        };
        let selected = resolve_model(available, model);
        let efforts = selected
            .map(|model| model.supported_reasoning_efforts.as_slice())
            .unwrap_or_default();
        let missing_model = model.is_some() && selected.is_none();
        let missing_effort = effort.is_some_and(|value| {
            !efforts
                .iter()
                .any(|effort| effort.reasoning_effort == value)
        });
        let inherit_model = parent.is_some() && defaults.inherit_model;
        let inherit_effort = parent.is_some() && defaults.inherit_effort;
        let mut model_options = inherit_option(parent.is_some());
        model_options.push((String::new(), "Account default".into()));
        if let Some(value) = model.filter(|_| missing_model && !inherit_model) {
            model_options.push((value.to_owned(), unavailable(value, models.is_some())));
        }
        model_options.extend(
            available
                .iter()
                .map(|model| (model.model.clone(), model.display_name.clone())),
        );
        let mut effort_options = inherit_option(parent.is_some());
        effort_options.push((String::new(), "Model default".into()));
        if let Some(value) = effort.filter(|_| missing_effort && !inherit_effort) {
            effort_options.push((
                value.to_owned(),
                unavailable(&effort_label(value), models.is_some()),
            ));
        }
        effort_options.extend(efforts.iter().map(|effort| {
            (
                effort.reasoning_effort.clone(),
                effort_label(&effort.reasoning_effort),
            )
        }));
        let model_target = target.clone();
        let effort_target = target.clone();
        let model_field = self.settings_select(
            "default-model",
            "Default model",
            if inherit_model {
                INHERIT
            } else {
                model.unwrap_or("")
            },
            model_options,
            parent.is_none() && available.is_empty() && model.is_none(),
            cx,
            move |ui, value, _, cx| ui.change_model_default(&model_target, &value, false, cx),
        );
        let effort_field = self.settings_select(
            "default-effort",
            "Reasoning effort",
            if inherit_effort {
                INHERIT
            } else {
                effort.unwrap_or("")
            },
            effort_options,
            parent.is_none() && efforts.is_empty() && effort.is_none(),
            cx,
            move |ui, value, _, cx| ui.change_model_default(&effort_target, &value, true, cx),
        );

        let caption = if !online {
            "Connect a Codex account to load models."
        } else if catalog.is_some_and(Result::is_err) {
            "Could not load the account’s models."
        } else if models.is_none() {
            "Loading the account’s models…"
        } else if available.is_empty() {
            "This account has no selectable models."
        } else if missing_model {
            "The saved model is unavailable for this account. New chats use the account default."
        } else if missing_effort {
            "The saved reasoning level is unavailable. New chats use the model default."
        } else if matches!(target, Target::Group(_)) {
            "Used for new chats in projects that inherit these settings."
        } else {
            "Used for new chats in this project."
        };
        div()
            .mt(px(16.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(12.))
                    .gap_y(px(8.))
                    .max_w(px(470.))
                    .child(
                        div()
                            .flex_1()
                            .flex_basis(px(160.))
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(label("Default model"))
                            .child(model_field),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex_basis(px(160.))
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(label("Reasoning effort"))
                            .child(effort_field),
                    ),
            )
            .child(note(caption).mt(px(8.)))
            .when_some(
                catalog.and_then(|result| result.as_ref().err()),
                |el, error| {
                    let account = account_id.unwrap_or("").to_owned();
                    el.child(note(error.clone()).text_color(rgb(ERROR))).child(
                        button("retry-settings-models", "Retry", "Retry")
                            .text_color(rgb(ACCENT))
                            .on_click(cx.listener(move |ui, _, window, cx| {
                                ui.invalidate_settings_catalog(&account);
                                ui.refresh_catalog_for_screen(window, cx);
                            })),
                    )
                },
            )
    }

    fn change_model_default(
        &mut self,
        target: &Target,
        value: &str,
        is_effort: bool,
        cx: &mut Context<Self>,
    ) {
        let (mut defaults, parent) = match target {
            Target::Project(id) => {
                let Some(project) = self.data.projects.iter().find(|project| &project.id == id)
                else {
                    return;
                };
                (ModelDefaults::from(project), self.parent_group(project))
            }
            Target::Group(id) => {
                let Some(group) = self
                    .data
                    .project_groups
                    .iter()
                    .find(|group| &group.id == id)
                else {
                    return;
                };
                (ModelDefaults::from(group), None)
            }
        };
        let inherit = value == INHERIT && parent.is_some();
        let selection = if inherit { None } else { field_value(value) };
        if is_effort {
            defaults.effort = selection;
            defaults.inherit_effort = inherit;
        } else {
            defaults.model = selection;
            defaults.inherit_model = inherit;
            let effective = if inherit {
                parent.and_then(|group| group.default_model.as_deref())
            } else {
                defaults.model.as_deref()
            };
            if let Some(models) = self
                .settings_account(target)
                .and_then(|id| self.settings.models.entries.get(id))
                .and_then(|entry| entry.models.as_ref())
                .and_then(|result| result.as_ref().ok())
                && !defaults.inherit_effort
                && let Some(effort) = defaults.effort.as_ref()
                && !resolve_model(models, effective).is_some_and(|model| {
                    model
                        .supported_reasoning_efforts
                        .iter()
                        .any(|supported| &supported.reasoning_effort == effort)
                })
            {
                defaults.effort = None;
            }
        }
        let result = match target {
            Target::Project(id) => core::set_project_model_defaults(
                &self.state,
                id.clone(),
                defaults.model,
                defaults.effort,
                defaults.inherit_model,
                defaults.inherit_effort,
            )
            .map(|_| ()),
            Target::Group(id) => core::set_project_group_model_defaults(
                &self.state,
                id.clone(),
                defaults.model,
                defaults.effort,
            )
            .map(|_| ()),
        };
        self.apply_settings_change(result, cx);
    }

    pub(super) fn render_archive_settings(
        &self,
        id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project = id.and_then(|id| self.data.projects.iter().find(|project| project.id == id));
        let (title, path) = project
            .map(|project| {
                (
                    project.name.clone(),
                    Some(project.path.to_string_lossy().into_owned()),
                )
            })
            .unwrap_or_else(|| {
                (
                    "Standalone chats".into(),
                    self.settings.standalone_path.clone(),
                )
            });
        heading(title, None)
            .when_some(path, |el, path| el.child(path_label(path)))
            .child(self.archived_chats(id, cx))
            .into_any_element()
    }

    fn archived_chats(&self, project: Option<&str>, cx: &mut Context<Self>) -> Div {
        let query = self
            .settings
            .archive_search
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let chats: Vec<_> = self
            .data
            .chats
            .iter()
            .rev()
            .filter(|chat| chat.project_id.as_deref() == project && chat.archived)
            .collect();
        let matching: Vec<_> = chats
            .iter()
            .copied()
            .filter(|chat| query.is_empty() || chat.title.to_lowercase().contains(&query))
            .collect();
        let total = matching.len();
        let limit = total.saturating_sub(1) / CHATS_PER_PAGE;
        let page = self.settings.archive_page.min(limit);
        let offset = page * CHATS_PER_PAGE;
        let change_page = |id, title, image, target: Option<usize>, cx: &mut Context<Self>| {
            let button = icon_button(id, title, image, MUTED).size(px(25.));
            if let Some(target) = target {
                button.on_click(cx.listener(move |ui, _, _, cx| {
                    ui.settings.archive_page = target;
                    cx.notify();
                }))
            } else {
                disabled_control(button)
            }
        };
        div()
            .mt(px(20.))
            .pt(px(14.))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .mb(px(8.))
                    .child(icon("archive", 16., MUTED))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Archived chats"),
                    )
                    .child(
                        div()
                            .font_family(MONO)
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(chats.len().to_string()),
                    ),
            )
            .when(chats.is_empty(), |el| {
                el.child(note("No archived chats.").my(px(6.)))
            })
            .when(!chats.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            input_field(&self.settings.archive_search, "Search archived chats", cx)
                                .flex_1()
                                .flex_basis(px(170.))
                                .max_w(px(300.)),
                        )
                        .when(total > CHATS_PER_PAGE, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(change_page(
                                        "previous-archived-page",
                                        "Previous page",
                                        "chevron-left",
                                        page.checked_sub(1),
                                        cx,
                                    ))
                                    .child(
                                        div()
                                            .font_family(MONO)
                                            .text_size(px(11.))
                                            .text_color(rgb(MUTED))
                                            .child(format!(
                                                "{}–{} of {total}",
                                                offset + 1,
                                                total.min(offset + CHATS_PER_PAGE)
                                            )),
                                    )
                                    .child(change_page(
                                        "next-archived-page",
                                        "Next page",
                                        "chevron-right",
                                        (page < limit).then_some(page + 1),
                                        cx,
                                    )),
                            )
                        }),
                )
                .when(total == 0, |el| {
                    el.child(note("No chats match your search.").my(px(6.)))
                })
                .child(
                    div().mt(px(5.)).children(
                        matching
                            .into_iter()
                            .skip(offset)
                            .take(CHATS_PER_PAGE)
                            .map(|chat| self.archived_chat_row(chat, cx)),
                    ),
                )
            })
    }

    fn archived_chat_row(&self, chat: &Chat, cx: &mut Context<Self>) -> Div {
        let open = chat.id.clone();
        let restore = chat.id.clone();
        let project = chat.project_id.clone();
        let key = SharedString::from(chat.id.clone());
        let activity = self.conversation.read(cx).activity(&chat.id);
        let row = button(
            (ElementId::from("archived-chat"), key.clone()),
            chat.title.clone(),
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(labeled_icon("message-square", chat.title.clone(), MUTED))
                .when_some(activity, |el, activity| {
                    let (name, color) = match activity {
                        ChatActivity::Working => ("loader-circle", ACCENT),
                        ChatActivity::Attention => ("circle-alert", WARN),
                        ChatActivity::Unread => ("circle-dot", ACCENT),
                    };
                    el.child(div().ml_auto().child(icon(name, 12., color)))
                }),
        )
        .flex_1()
        .justify_start()
        .min_w_0()
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .on_click(cx.listener(move |ui, _, window, cx| {
            ui.select_history(project.clone(), open.clone(), window, cx)
        }));
        let row = self.menu_trigger(
            row,
            vec![
                MenuEntry {
                    title: "Open chat",
                    icon: "message-square",
                    command: Command::OpenChat(chat.project_id.clone(), chat.id.clone()),
                },
                MenuEntry {
                    title: "Rename chat",
                    icon: "pencil",
                    command: Command::RenameChat(chat.id.clone(), chat.title.clone()),
                },
                MenuEntry {
                    title: "Copy chat ID",
                    icon: "copy",
                    command: Command::Copy(chat.id.clone()),
                },
                MenuEntry {
                    title: "Restore chat",
                    icon: "archive-restore",
                    command: Command::ArchiveChat(chat.id.clone(), false),
                },
            ],
            cx,
        );
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(row)
            .child(
                button(
                    (ElementId::from("restore-archived-chat"), key),
                    format!("Restore {}", chat.title),
                    labeled_icon("archive-restore", "Restore", ACCENT),
                )
                .flex_none()
                .text_color(rgb(ACCENT))
                .on_click(cx.listener(move |ui, _, window, cx| {
                    ui.run_command(Command::ArchiveChat(restore.clone(), false), window, cx)
                })),
            )
    }
}

fn path_label(path: String) -> Div {
    note(path).font_family(MONO).line_height(px(18.)).mt(px(8.))
}

fn inherits_account(project: &Project) -> bool {
    project
        .inherit_account
        .unwrap_or(project.default_account.is_none())
}

fn inherit_option(parent: bool) -> Vec<OptionEntry> {
    parent
        .then(|| (INHERIT.to_owned(), "Inherit from parent".to_owned()))
        .into_iter()
        .collect()
}

fn resolve_model<'a>(models: &'a [Model], value: Option<&str>) -> Option<&'a Model> {
    if let Some(value) = value {
        models.iter().find(|model| model.model == value)
    } else {
        models
            .iter()
            .find(|model| model.is_default)
            .or_else(|| models.first())
    }
}

fn unavailable(label: &str, ready: bool) -> String {
    if ready {
        format!("{label} (unavailable)")
    } else {
        label.to_owned()
    }
}

fn effort_label(value: &str) -> String {
    match value {
        "xhigh" => "Extra high".into(),
        "xhigher" => "Extra higher".into(),
        _ => {
            let mut chars = value.chars();
            let first = chars.next().into_iter().flat_map(char::to_uppercase);
            first
                .chain(chars.map(|ch| if ch == '_' { ' ' } else { ch }))
                .collect()
        }
    }
}
