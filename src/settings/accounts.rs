use super::*;
use chrono::{DateTime, Local};
use gpui::{Pixels, accesskit::Role};
use kraiven_core::{self as core, codex::Action, store::Account};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

pub(super) struct Accounts {
    pub(super) name: Entity<TextInput>,
    pub(super) profiles: HashMap<String, ProfileStatus>,
    pending: Option<String>,
    active_login: Option<String>,
    login_id: Option<String>,
    adding: bool,
    serial: u64,
    show_usage: bool,
    usage_focus: FocusHandle,
    usage_trigger: FocusHandle,
    usage_bounds: Bounds<Pixels>,
    usage_height: Pixels,
}

#[derive(Default)]
pub(super) struct ProfileStatus {
    pub(super) account: Option<ConnectedAccount>,
    quota: Option<Quota>,
    loading: bool,
    serial: u64,
    error: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ConnectedAccount {
    email: Option<String>,
    workspace_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Quota {
    rate_limits: Limits,
    #[serde(default)]
    rate_limits_by_limit_id: Option<BTreeMap<String, Limits>>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Limits {
    limit_id: Option<String>,
    limit_name: Option<String>,
    primary: Option<QuotaWindow>,
    secondary: Option<QuotaWindow>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuotaWindow {
    used_percent: f64,
    window_duration_mins: Option<u64>,
    resets_at: Option<i64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Login,
    Cancel,
    Disconnect,
    Remove,
    Refresh,
}

impl Accounts {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            name: cx.new(|cx| {
                let mut input = TextInput::new(InputMode::SingleLine, "e.g. Personal", cx);
                input.set_label("Profile name", cx);
                input
            }),
            profiles: HashMap::new(),
            pending: None,
            active_login: None,
            login_id: None,
            adding: false,
            serial: 0,
            show_usage: false,
            usage_focus: cx.focus_handle(),
            usage_trigger: cx.focus_handle().tab_stop(true),
            usage_bounds: Bounds::default(),
            usage_height: px(460.),
        }
    }

    fn accepts_add(&self, name: &str) -> bool {
        !self.adding
            && self.pending.is_none()
            && self.active_login.is_none()
            && !name.is_empty()
            && name.chars().count() <= 60
    }

    fn clear_login(&mut self, id: &str) {
        if self.active_login.as_deref() == Some(id) {
            self.active_login = None;
            self.login_id = None;
        }
    }
}

impl Workspace {
    pub(super) fn init_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(
            &self.settings.accounts.name,
            window,
            |ui, _, event, window, cx| match event {
                InputEvent::Changed => cx.notify(),
                InputEvent::Submit => ui.add_account(window, cx),
                _ => {}
            },
        )
        .detach();
        cx.on_focus_out(
            &self.settings.accounts.usage_focus,
            window,
            |ui, _, window, cx| {
                if ui.settings.accounts.show_usage
                    && !ui.settings.accounts.usage_trigger.is_focused(window)
                {
                    ui.close_account_usage(false, window, cx);
                }
            },
        )
        .detach();

        let mut events = self.state.subscribe_codex();
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.recv().await {
                let updated =
                    this.update_in(cx, |ui, window, cx| ui.account_event(event, window, cx));
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
        self.refresh_profiles(window, cx);
    }

    pub(super) fn refresh_profiles(&mut self, window: &Window, cx: &mut Context<Self>) {
        let ids: Vec<_> = self
            .data
            .accounts
            .iter()
            .filter(|account| {
                let a = &self.settings.accounts;
                a.active_login.as_ref() != Some(&account.id)
                    && a.pending.as_ref() != Some(&account.id)
                    && !a
                        .profiles
                        .get(&account.id)
                        .is_some_and(|status| status.loading)
            })
            .map(|account| account.id.clone())
            .collect();
        for id in ids {
            self.refresh_profile(id, window, cx);
        }
    }

    fn refresh_profile(&mut self, id: String, window: &Window, cx: &mut Context<Self>) {
        if !self.data.accounts.iter().any(|account| account.id == id) {
            return;
        }
        let accounts = &mut self.settings.accounts;
        accounts.serial += 1;
        let serial = accounts.serial;
        let status = accounts.profiles.entry(id.clone()).or_default();
        status.serial = serial;
        status.loading = true;
        status.error = None;
        cx.notify();
        let state = self.state.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = core::codex_action(
                &state,
                Action::Account {
                    account_id: id.clone(),
                },
            )
            .await
            .and_then(|value| {
                serde_json::from_value::<Option<ConnectedAccount>>(value)
                    .map_err(|error| error.to_string())
            });
            let connected = result.as_ref().is_ok_and(Option::is_some);
            let accepted = this
                .update_in(cx, |ui, window, cx| {
                    let Some(status) = ui
                        .settings
                        .accounts
                        .profiles
                        .get_mut(&id)
                        .filter(|s| s.serial == serial)
                    else {
                        return false;
                    };
                    status.loading = connected;
                    match result {
                        Ok(account) => status.account = account,
                        Err(error) => {
                            status.account = None;
                            status.error = Some(error);
                        }
                    }
                    if !connected {
                        status.quota = None;
                    }
                    ui.refresh_catalog_for_screen(window, cx);
                    cx.notify();
                    connected
                })
                .unwrap_or_default();
            if !accepted {
                return;
            }
            let quota = core::codex_action(
                &state,
                Action::Quota {
                    account_id: id.clone(),
                },
            )
            .await
            .and_then(|value| {
                serde_json::from_value::<Quota>(value).map_err(|error| error.to_string())
            });
            let _ = this.update_in(cx, |ui, _, cx| {
                if let Some(status) = ui
                    .settings
                    .accounts
                    .profiles
                    .get_mut(&id)
                    .filter(|s| s.serial == serial)
                {
                    status.loading = false;
                    match quota {
                        Ok(quota) => status.quota = Some(quota),
                        Err(error) => status.error = Some(error),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn account_event(&mut self, event: Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(method) = event["method"].as_str() else {
            return;
        };
        if method == "turn/completed" && self.screen.last() == Some(&Screen::Usage) {
            self.load_usage(window, cx);
            return;
        }
        let Some(id) = event["accountId"].as_str() else {
            return;
        };
        if !self.data.accounts.iter().any(|account| account.id == id) {
            return;
        }
        let params = &event["params"];
        match method {
            "account/login/completed" => {
                let accounts = &mut self.settings.accounts;
                if accounts.active_login.as_deref() != Some(id)
                    || accounts
                        .login_id
                        .as_deref()
                        .is_some_and(|active| params["loginId"].as_str() != Some(active))
                {
                    return;
                }
                accounts.clear_login(id);
                if params["success"].as_bool() == Some(true) {
                    self.refresh(cx);
                    self.refresh_profile(id.to_owned(), window, cx);
                } else if let Some(error) = params["error"].as_str() {
                    self.error = Some(error.to_owned());
                }
                cx.notify();
            }
            "account/updated" => {
                self.invalidate_settings_catalog(id);
                self.refresh_profile(id.to_owned(), window, cx);
            }
            "account/rateLimits/updated" => {
                if let Some(status) = self.settings.accounts.profiles.get_mut(id)
                    && status.account.is_some()
                    && let Ok(update) =
                        serde_json::from_value::<Limits>(params["rateLimits"].clone())
                {
                    if let Some(quota) = &mut status.quota {
                        quota.merge(update);
                    } else {
                        status.quota = Some(Quota {
                            rate_limits: update,
                            rate_limits_by_limit_id: None,
                        });
                    }
                    cx.notify();
                }
            }
            "connection/closed" => {
                let accounts = &mut self.settings.accounts;
                accounts.clear_login(id);
                accounts.profiles.insert(
                    id.to_owned(),
                    ProfileStatus {
                        error: Some("Codex disconnected.".into()),
                        ..ProfileStatus::default()
                    },
                );
                self.invalidate_settings_catalog(id);
                cx.notify();
            }
            _ => {}
        }
    }

    fn add_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .settings
            .accounts
            .name
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if !self.settings.accounts.accepts_add(&name) {
            return;
        }
        self.settings.accounts.adding = true;
        cx.notify();
        let state = self.state.clone();
        self.run(
            window,
            cx,
            async move {
                Ok(
                    core::codex_action(&state, Action::AddProfile { label: name })
                        .await
                        .and_then(|value| {
                            value["id"]
                                .as_str()
                                .map(str::to_owned)
                                .ok_or_else(|| "Codex did not return a profile ID.".into())
                        }),
                )
            },
            |ui, result, window, cx| {
                ui.settings.accounts.adding = false;
                match result {
                    Ok(id) => {
                        ui.settings
                            .accounts
                            .name
                            .update(cx, |input, cx| input.set_value("", cx));
                        ui.refresh(cx);
                        ui.operate_profile(id, Operation::Login, window, cx);
                    }
                    Err(error) => ui.error = Some(error),
                }
                cx.notify();
            },
        );
    }

    fn operate_profile(
        &mut self,
        id: String,
        operation: Operation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if operation == Operation::Refresh {
            self.refresh_profile(id, window, cx);
            return;
        }
        if self.settings.accounts.pending.is_some() {
            return;
        }
        if operation != Operation::Cancel && self.settings.accounts.active_login.is_some() {
            return;
        }
        self.settings.accounts.pending = Some(id.clone());
        if operation == Operation::Login {
            self.settings.accounts.active_login = Some(id.clone());
            self.settings.accounts.login_id = None;
        }
        cx.notify();
        let state = self.state.clone();
        let action = match operation {
            Operation::Login => Action::Login {
                account_id: id.clone(),
            },
            Operation::Cancel => Action::CancelLogin {
                account_id: id.clone(),
            },
            Operation::Disconnect => Action::Logout {
                account_id: id.clone(),
            },
            Operation::Remove => Action::RemoveProfile {
                account_id: id.clone(),
            },
            Operation::Refresh => return,
        };
        self.run(
            window,
            cx,
            async move { Ok(core::codex_action(&state, action).await) },
            move |ui, result, window, cx| {
                let accounts = &mut ui.settings.accounts;
                accounts.pending = None;
                match result {
                    Ok(value) => match operation {
                        Operation::Login => {
                            if accounts.active_login.as_ref() == Some(&id) {
                                accounts.login_id = value["loginId"].as_str().map(str::to_owned);
                            }
                        }
                        Operation::Cancel => accounts.clear_login(&id),
                        Operation::Disconnect => {
                            accounts
                                .profiles
                                .insert(id.clone(), ProfileStatus::default());
                            ui.invalidate_settings_catalog(&id);
                            ui.refresh_catalog_for_screen(window, cx);
                        }
                        Operation::Remove => {
                            accounts.profiles.remove(&id);
                            ui.invalidate_settings_catalog(&id);
                            ui.refresh(cx);
                            ui.refresh_catalog_for_screen(window, cx);
                        }
                        Operation::Refresh => {}
                    },
                    Err(error) => {
                        if operation == Operation::Login {
                            accounts.clear_login(&id);
                        }
                        ui.error = Some(error);
                    }
                }
                cx.notify();
            },
        );
    }

    pub(super) fn render_accounts(&self, cx: &mut Context<Self>) -> AnyElement {
        let accounts = &self.settings.accounts;
        let valid = accounts.accepts_add(accounts.name.read(cx).value().trim());
        let add_text = if accounts.adding {
            "Creating…"
        } else {
            "Add account"
        };
        let add = action_button("add-account", add_text, Some("plus"), true);
        let add = if valid {
            add.on_click(cx.listener(|ui, _, window, cx| ui.add_account(window, cx)))
        } else {
            disabled_control(add)
        };
        div()
            .child(heading(
                "Codex accounts",
                Some("Connect your ChatGPT accounts and check their usage limits.".into()),
            ))
            .child(
                div()
                    .pt(px(19.))
                    .pb(px(18.))
                    .mb(px(3.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(label("Profile name").mb(px(6.)))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                input_field(&accounts.name, "Profile name", cx)
                                    .flex_1()
                                    .min_w(px(130.))
                                    .max_w(px(280.)),
                            )
                            .child(add),
                    ),
            )
            .children(
                self.data
                    .accounts
                    .iter()
                    .map(|account| self.render_profile(account, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .mt(px(15.))
                    .child(icon("key-round", 15., MUTED))
                    .child(note("Codex handles sign-in in your browser.")),
            )
            .into_any_element()
    }

    fn render_profile(&self, profile: &Account, cx: &mut Context<Self>) -> Div {
        let accounts = &self.settings.accounts;
        let status = accounts.profiles.get(&profile.id);
        let account = status.and_then(|status| status.account.as_ref());
        let connected = account.is_some();
        let busy = accounts.pending.is_some();
        let loading = status.is_some_and(|status| status.loading);
        let waiting = accounts.active_login.as_ref() == Some(&profile.id);
        let login = accounts.active_login.is_some();
        let error = status.and_then(|status| status.error.clone());
        let removable = !connected
            && !self
                .data
                .chats
                .iter()
                .any(|chat| chat.account_id == profile.id);
        let email = account
            .and_then(|account| account.email.as_deref())
            .or(profile.email.as_deref())
            .unwrap_or("ChatGPT");
        let identity = account
            .and_then(|account| account.workspace_name.as_deref())
            .map_or_else(
                || email.to_owned(),
                |workspace| format!("{email} · {workspace}"),
            );
        let state = if waiting {
            "Sign-in pending"
        } else if connected {
            "Connected"
        } else if loading {
            "Checking…"
        } else {
            "Disconnected"
        };
        let mut actions = div().flex().flex_wrap().gap(px(7.)).mt(px(12.));
        if waiting {
            actions = actions.child(self.profile_action(
                profile,
                Operation::Cancel,
                "Cancel sign-in",
                Some("x"),
                busy,
                cx,
            ));
        } else {
            actions = actions
                .when(!connected, |el| {
                    el.child(self.profile_action(
                        profile,
                        Operation::Login,
                        "Connect in browser",
                        Some("arrow-up-right"),
                        busy || login || accounts.adding,
                        cx,
                    ))
                })
                .when(connected, |el| {
                    el.child(self.profile_action(
                        profile,
                        Operation::Refresh,
                        "Refresh usage",
                        Some("refresh-cw"),
                        busy || loading,
                        cx,
                    ))
                })
                .when(connected || error.is_some(), |el| {
                    el.child(self.profile_action(
                        profile,
                        Operation::Disconnect,
                        "Disconnect",
                        None,
                        busy || login,
                        cx,
                    ))
                })
                .when(removable, |el| {
                    el.child(self.profile_action(
                        profile,
                        Operation::Remove,
                        "Remove profile",
                        None,
                        busy || login,
                        cx,
                    ))
                });
        }
        div().child(
            div()
                .id(SharedString::from(profile.id.clone()))
                .py(px(17.))
                .border_b_1()
                .border_color(rgb(LINE))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .size(px(36.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgb(CONTROL))
                                .border_1()
                                .border_color(rgb(STRONG_LINE))
                                .rounded(px(8.))
                                .child(icon("circle-user-round", 20., ACCENT)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(profile.label.clone()),
                                )
                                .child(note(identity)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .text_size(px(11.))
                                .text_color(rgb(MUTED))
                                .child(div().size(px(6.)).rounded_full().bg(rgb(if connected {
                                    ACCENT
                                } else {
                                    MUTED
                                })))
                                .child(state),
                        ),
                )
                .when_some(error, |el, error| {
                    el.child(
                        div()
                            .id("account-error")
                            .role(Role::Alert)
                            .mt(px(8.))
                            .text_color(rgb(ERROR))
                            .child(error),
                    )
                })
                .when(waiting, |el| {
                    el.child(
                        note("In your browser, sign in with the ChatGPT account for this profile.")
                            .mt(px(8.)),
                    )
                })
                .when(connected, |el| {
                    el.child(
                        quota_list(status.and_then(|status| status.quota.as_ref()), loading)
                            .mt(px(12.)),
                    )
                })
                .child(actions),
        )
    }

    fn profile_action(
        &self,
        profile: &Account,
        operation: Operation,
        title: &'static str,
        image: Option<&str>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = (
            ElementId::from(title),
            SharedString::from(profile.id.clone()),
        );
        let action = if image.is_some() {
            action_button(id, title, image, false)
        } else {
            button(id, title, title).text_color(rgb(ACCENT))
        }
        .h(px(29.))
        .text_size(px(12.));
        if disabled {
            return disabled_control(action);
        }
        let profile_id = profile.id.clone();
        action.on_click(cx.listener(move |ui, _, window, cx| {
            ui.operate_profile(profile_id.clone(), operation, window, cx)
        }))
    }

    fn close_account_usage(&mut self, restore: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.accounts.show_usage = false;
        if restore {
            window.focus(&self.settings.accounts.usage_trigger, cx);
        }
        cx.notify();
    }

    pub(crate) fn render_account_usage(&self, cx: &mut Context<Self>) -> AnyElement {
        let accounts = &self.settings.accounts;
        let show = accounts.show_usage;
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let trigger_bounds = bounds.clone();
        let trigger = button(
            "account-usage-trigger",
            "Codex usage",
            div()
                .flex()
                .w_full()
                .items_center()
                .gap(px(8.))
                .child(icon(
                    "chart-no-axes-column-increasing",
                    17.,
                    if show { ACCENT } else { MUTED },
                ))
                .child(div().flex_1().child("Codex usage"))
                .child(icon("chevron-right", 14., MUTED)),
        )
        .track_focus(&accounts.usage_trigger)
        .aria_expanded(show)
        .w_full()
        .justify_start()
        .text_size(px(12.))
        .text_color(rgb(if show { ACCENT } else { MUTED }))
        .when(show, |el| {
            el.bg(rgb(SELECTED))
                .border_1()
                .border_color(rgb(STRONG_LINE))
        })
        .on_click(cx.listener(move |ui, _, window, cx| {
            if ui.settings.accounts.show_usage {
                ui.close_account_usage(true, window, cx);
            } else {
                let accounts = &mut ui.settings.accounts;
                accounts.show_usage = true;
                accounts.usage_bounds = trigger_bounds.get();
                accounts.usage_height = px(460.).min(window.viewport_size().height - px(94.));
                window.focus(&accounts.usage_focus, cx);
                ui.refresh_profiles(window, cx);
                cx.notify();
            }
        }));
        div()
            .flex_none()
            .mx(px(8.))
            .py(px(7.))
            .border_t_1()
            .border_color(rgb(LINE))
            .on_children_prepainted(move |children, _, _| {
                if let Some(bounds_value) = children.first() {
                    bounds.set(*bounds_value);
                }
            })
            .child(trigger)
            .when(show, |el| el.child(self.account_usage_popover(cx)))
            .into_any_element()
    }

    fn account_usage_popover(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let accounts = &self.settings.accounts;
        let bounds = accounts.usage_bounds;
        let list = div()
            .id("account-usage-list")
            .min_h_0()
            .overflow_y_scroll()
            .px(px(12.))
            .when(self.data.accounts.is_empty(), |el| {
                el.child(note("No Codex accounts configured.").py(px(10.)))
            })
            .children(
                self.data
                    .accounts
                    .iter()
                    .enumerate()
                    .map(|(index, profile)| {
                        let status = accounts.profiles.get(&profile.id);
                        let account = status.and_then(|status| status.account.as_ref());
                        let email = account
                            .and_then(|account| account.email.clone())
                            .or(profile.email.clone());
                        let loading = status.is_some_and(|status| status.loading);
                        let error = status.and_then(|status| status.error.clone());
                        let message = if accounts.active_login.as_ref() == Some(&profile.id) {
                            Some(("Sign-in pending".into(), MUTED))
                        } else if loading {
                            Some(("Checking usage…".into(), MUTED))
                        } else if let Some(error) = &error {
                            Some((error.clone(), ERROR))
                        } else if account.is_none() {
                            Some(("Disconnected".into(), MUTED))
                        } else {
                            None
                        };
                        div()
                            .id(("account-quota-profile", index))
                            .py(px(10.))
                            .when(index > 0, |el| el.border_t_1().border_color(rgb(LINE)))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(profile.label.clone()),
                            )
                            .when_some(email, |el, email| el.child(note(email)))
                            .when_some(message, |el, (message, color)| {
                                el.child(note(message).mt(px(4.)).text_color(rgb(color)))
                            })
                            .when(account.is_some(), |el| {
                                el.child(
                                    quota_list(
                                        status.and_then(|status| status.quota.as_ref()),
                                        loading || error.is_some(),
                                    )
                                    .mt(px(8.)),
                                )
                            })
                    }),
            );
        let panel = div()
            .id("account-usage")
            .track_focus(&accounts.usage_focus)
            .role(Role::Dialog)
            .aria_label("Codex usage")
            .occlude()
            .flex()
            .flex_col()
            .w(px(352.))
            .max_h(accounts.usage_height)
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(STRONG_LINE))
            .rounded(px(8.))
            .shadow_lg()
            .on_mouse_down_out(
                cx.listener(move |ui, event: &gpui::MouseDownEvent, window, cx| {
                    if !bounds.contains(&event.position) {
                        ui.close_account_usage(false, window, cx);
                    }
                }),
            )
            .on_key_down(cx.listener(|ui, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    ui.close_account_usage(true, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(px(12.))
                    .pr(px(6.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Codex usage"),
                    )
                    .child(
                        icon_button("close-usage-popover", "Close Codex usage", "x", MUTED)
                            .size(px(26.))
                            .on_click(cx.listener(|ui, _, window, cx| {
                                ui.close_account_usage(true, window, cx)
                            })),
                    ),
            )
            .child(list);
        deferred(
            anchored()
                .anchor(Anchor::BottomLeft)
                .attach(bounds, Anchor::BottomRight)
                .offset(point(px(17.), px(0.)))
                .snap_to_window_with_margin(px(6.))
                .child(panel),
        )
        .with_priority(2)
    }
}

impl Quota {
    fn merge(&mut self, mut incoming: Limits) {
        let key = incoming.limit_id.clone().unwrap_or_else(|| "codex".into());
        let baseline = self
            .rate_limits
            .limit_id
            .clone()
            .unwrap_or_else(|| "codex".into());
        let limits = self
            .rate_limits_by_limit_id
            .get_or_insert_with(BTreeMap::new);
        let previous = limits
            .get(&key)
            .or_else(|| (key == baseline).then_some(&self.rate_limits));
        if let Some(previous) = previous {
            incoming.limit_name = incoming.limit_name.or_else(|| previous.limit_name.clone());
            incoming.primary = incoming.primary.or_else(|| previous.primary.clone());
            incoming.secondary = incoming.secondary.or_else(|| previous.secondary.clone());
        }
        if key == baseline {
            self.rate_limits = incoming.clone();
        } else {
            limits
                .entry(baseline)
                .or_insert_with(|| self.rate_limits.clone());
        }
        limits.insert(key, incoming);
    }
}

fn quota_list(quota: Option<&Quota>, loading: bool) -> Div {
    let present = |limit: &&Limits| limit.primary.is_some() || limit.secondary.is_some();
    let mut limits: Vec<_> = quota
        .and_then(|quota| quota.rate_limits_by_limit_id.as_ref())
        .into_iter()
        .flat_map(|by_id| by_id.values())
        .filter(present)
        .collect();
    if limits.is_empty() {
        limits.extend(quota.map(|quota| &quota.rate_limits).filter(present));
    }
    let names = limits.len() > 1;
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .when(limits.is_empty() && !loading, |el| {
            el.child(note(
                "Codex has not reported usage limits for this account.",
            ))
        })
        .children(limits.into_iter().enumerate().map(|(index, limit)| {
            div()
                .id(("quota-limit", index))
                .when(names, |el| {
                    el.child(
                        note(
                            limit
                                .limit_name
                                .as_ref()
                                .or(limit.limit_id.as_ref())
                                .map_or("Codex", String::as_str)
                                .to_owned(),
                        )
                        .mb(px(5.)),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x(px(16.))
                        .gap_y(px(9.))
                        .children(
                            limit
                                .primary
                                .iter()
                                .chain(limit.secondary.iter())
                                .enumerate()
                                .map(|(index, quota)| render_quota_window(index, quota)),
                        ),
                )
        }))
}

fn render_quota_window(index: usize, quota: &QuotaWindow) -> Div {
    let label = match quota.window_duration_mins {
        None | Some(0) => "Usage window".into(),
        Some(mins) if mins % 1440 == 0 => format!("{} d", mins / 1440),
        Some(mins) if mins % 60 == 0 => format!("{} h", mins / 60),
        Some(mins) => format!("{mins} min"),
    };
    let percent = quota.used_percent;
    let used = format!("{}% used", percent.round());
    let reset = quota
        .resets_at
        .and_then(|value| DateTime::from_timestamp(value, 0))
        .map(|date| {
            format!(
                "Resets · {}",
                date.with_timezone(&Local).format("%b %-d, %Y, %-I:%M %p")
            )
        });
    div()
        .flex_1()
        .flex_basis(px(145.))
        .min_w_0()
        .text_size(px(12.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(label.clone())
                .child(
                    div()
                        .font_family(MONO)
                        .text_size(px(11.))
                        .text_color(rgb(ACCENT))
                        .child(used),
                ),
        )
        .child(
            div()
                .id(("quota-window", index))
                .role(Role::ProgressIndicator)
                .aria_label(format!("{label} usage"))
                .aria_min_numeric_value(0.)
                .aria_max_numeric_value(100.)
                .aria_numeric_value(percent)
                .w_full()
                .h(px(7.))
                .my(px(6.))
                .bg(rgb(CONTROL))
                .rounded_full()
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(gpui::relative(percent.clamp(0., 100.) as f32 / 100.))
                        .bg(rgb(ACCENT)),
                ),
        )
        .when_some(reset, |el, reset| el.child(note(reset).text_size(px(11.))))
}
