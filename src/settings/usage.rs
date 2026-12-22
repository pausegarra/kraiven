use super::*;
use chrono::{Days, NaiveDate, Utc};
use gpui::{Render, relative};
use kraiven_core::{
    self as core,
    usage::{Tokens, UsageReport, UsageRow},
};
use std::collections::{HashMap, HashSet};

const ROWS_PER_PAGE: usize = 20;
const DEFAULT_PERIOD: &str = "30";

pub(super) struct Usage {
    report: Option<UsageReport>,
    loading: bool,
    reload_requested: bool,
    error: Option<String>,
    period: String,
    pub(super) start: Entity<TextInput>,
    pub(super) end: Entity<TextInput>,
    account: String,
    project: String,
    selected: Option<DateRange>,
    breakdown: Breakdown,
    limit: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Breakdown {
    Agents,
    Projects,
    Accounts,
    Models,
    Dates,
}

impl Breakdown {
    const ALL: [Self; 5] = [
        Self::Agents,
        Self::Projects,
        Self::Accounts,
        Self::Models,
        Self::Dates,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Agents => "Agents",
            Self::Projects => "Projects",
            Self::Accounts => "Accounts",
            Self::Models => "Models",
            Self::Dates => "Dates",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DateRange {
    start: NaiveDate,
    end: NaiveDate,
}

struct Bucket {
    range: DateRange,
    total: u64,
}

#[derive(Default)]
struct Group<'a> {
    name: String,
    detail: Option<String>,
    tokens: Tokens,
    threads: HashSet<&'a str>,
}

impl Usage {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            report: None,
            loading: false,
            reload_requested: false,
            error: None,
            period: DEFAULT_PERIOD.into(),
            start: date_input("Start date", cx),
            end: date_input("End date", cx),
            account: String::new(),
            project: String::new(),
            selected: None,
            breakdown: Breakdown::Agents,
            limit: ROWS_PER_PAGE,
        }
    }

    pub(super) fn reset(&mut self, cx: &mut Context<Workspace>) {
        self.report = None;
        self.error = None;
        self.period = DEFAULT_PERIOD.into();
        self.account.clear();
        self.project.clear();
        self.breakdown = Breakdown::Agents;
        self.clear_selection();
        let range = DateRange::preceding_days(30);
        self.start
            .update(cx, |input, cx| input.set_value(range.start.to_string(), cx));
        self.end
            .update(cx, |input, cx| input.set_value(range.end.to_string(), cx));
    }

    pub(super) fn clear_selection(&mut self) {
        self.selected = None;
        self.limit = ROWS_PER_PAGE;
    }

    fn range(&self, cx: &App) -> Result<Option<DateRange>, ()> {
        match self.period.as_str() {
            "all" => Ok(None),
            "custom" => DateRange::parse(self.start.read(cx).value(), self.end.read(cx).value())
                .map(Some)
                .ok_or(()),
            days => Ok(Some(DateRange::preceding_days(days.parse().unwrap_or(30)))),
        }
    }
}

impl DateRange {
    fn preceding_days(days: u64) -> Self {
        let end = Utc::now().date_naive();
        Self {
            start: end - Days::new(days.saturating_sub(1)),
            end,
        }
    }

    fn parse(start: &str, end: &str) -> Option<Self> {
        let start = NaiveDate::parse_from_str(start.trim(), "%Y-%m-%d").ok()?;
        let end = NaiveDate::parse_from_str(end.trim(), "%Y-%m-%d").ok()?;
        (start <= end).then_some(Self { start, end })
    }

    fn label(self) -> String {
        if self.start == self.end {
            full_date(self.start)
        } else {
            format!("{} – {}", full_date(self.start), full_date(self.end))
        }
    }

    fn contains(self, date: NaiveDate) -> bool {
        self.start <= date && date <= self.end
    }
}

impl Workspace {
    pub(super) fn load_usage(&mut self, window: &Window, cx: &mut Context<Self>) {
        let usage = &mut self.settings.usage;
        if usage.loading {
            usage.reload_requested = true;
            return;
        }
        usage.loading = true;
        usage.error = None;
        cx.notify();
        let state = self.state.clone();
        self.run(
            window,
            cx,
            async move { Ok(core::usage_report(&state).await) },
            |ui, result, window, cx| {
                let usage = &mut ui.settings.usage;
                usage.loading = false;
                match result {
                    Ok(report) => usage.report = Some(report),
                    Err(error) => usage.error = Some(error),
                }
                if std::mem::take(&mut usage.reload_requested)
                    && ui.screen.last() == Some(&Screen::Usage)
                {
                    ui.load_usage(window, cx);
                }
                cx.notify();
            },
        );
    }

    pub(super) fn render_usage(&self, cx: &mut Context<Self>) -> AnyElement {
        let usage = &self.settings.usage;
        let range = usage.range(cx);
        let source = usage
            .report
            .as_ref()
            .map(|report| report.rows.as_slice())
            .unwrap_or_default();
        let rows: Vec<_> = range
            .ok()
            .into_iter()
            .flat_map(|range| {
                source.iter().filter_map(move |row| {
                    if !usage.account.is_empty() && row.account_id != usage.account {
                        return None;
                    }
                    if !usage.project.is_empty()
                        && row.project_id.as_deref().unwrap_or("standalone") != usage.project
                    {
                        return None;
                    }
                    let date = NaiveDate::parse_from_str(&row.date, "%Y-%m-%d").ok()?;
                    range
                        .is_none_or(|range| range.contains(date))
                        .then_some((row, date))
                })
            })
            .collect();

        let refresh = action_button("refresh-usage", "Refresh", Some("refresh-cw"), false);
        let refresh = if usage.loading {
            disabled_control(refresh)
        } else {
            refresh.on_click(cx.listener(|ui, _, window, cx| ui.load_usage(window, cx)))
        };
        div().child(div().flex().flex_wrap().justify_between().gap(px(8.))
            .child(heading("Usage", Some("Token usage from Kraiven chats and their subagents. Dates are in UTC.".into())))
            .child(refresh.mt(px(1.))))
            .child(self.usage_filters(source, cx))
            .when(range.is_err(), |el| el.child(usage_alert("Enter a start date and an end date in chronological order.")))
            .when_some(usage.error.as_ref(), |el, error| el.child(usage_alert(format!("Could not read local usage. {error}"))))
            .when(usage.report.as_ref().is_some_and(|report| report.unreadable > 0),
                |el| el.child(usage_alert("Some session files could not be read. Totals reflect the files Kraiven could open.")))
            .when(range.is_ok(), |el| {
                if rows.is_empty() {
                    el.when(usage.error.is_none(), |el| el.child(usage_empty(usage.loading, !source.is_empty())))
                } else {
                    let chart_range = range.ok().flatten().unwrap_or_else(|| {
                        let dates = rows.iter().map(|(_, date)| *date);
                        DateRange { start: dates.clone().min().unwrap(), end: dates.max().unwrap() }
                    });
                    el.child(usage_metrics(&rows))
                        .child(self.usage_chart(chart_range, &rows, cx))
                        .child(self.usage_breakdown(&rows, cx))
                }
            })
            .into_any_element()
    }

    fn usage_filters(&self, rows: &[UsageRow], cx: &mut Context<Self>) -> Div {
        let usage = &self.settings.usage;
        let period = [
            ("7", "Last 7 days"),
            ("30", "Last 30 days"),
            ("90", "Last 90 days"),
            ("all", "All time"),
            ("custom", "Custom range"),
        ]
        .into_iter()
        .map(|(value, label)| (value.to_owned(), label.to_owned()))
        .collect();
        let account = std::iter::once((String::new(), "All accounts".into()))
            .chain(
                self.data
                    .accounts
                    .iter()
                    .map(|profile| (profile.id.clone(), profile.label.clone())),
            )
            .collect();
        let project = std::iter::once((String::new(), "All workspaces".into()))
            .chain(
                rows.iter()
                    .any(|row| row.project_id.is_none())
                    .then(|| ("standalone".into(), "Standalone chats".into())),
            )
            .chain(
                self.data
                    .projects
                    .iter()
                    .map(|project| (project.id.clone(), project.name.clone())),
            )
            .collect();
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(12.))
            .gap_y(px(10.))
            .mt(px(23.))
            .mb(px(16.))
            .child(filter_field(
                "Period",
                self.settings_select(
                    "usage-period",
                    "Period",
                    &usage.period,
                    period,
                    false,
                    cx,
                    |ui, value, _, cx| {
                        ui.settings.usage.period = value;
                        ui.settings.usage.clear_selection();
                        cx.notify();
                    },
                ),
            ))
            .when(usage.period == "custom", |el| {
                el.child(filter_field(
                    "Start date",
                    input_field(&usage.start, "Start date", cx),
                ))
                .child(filter_field(
                    "End date",
                    input_field(&usage.end, "End date", cx),
                ))
            })
            .child(filter_field(
                "Account",
                self.settings_select(
                    "usage-account",
                    "Account",
                    &usage.account,
                    account,
                    false,
                    cx,
                    |ui, value, _, cx| {
                        ui.settings.usage.account = value;
                        ui.settings.usage.clear_selection();
                        cx.notify();
                    },
                ),
            ))
            .child(filter_field(
                "Project",
                self.settings_select(
                    "usage-project",
                    "Project",
                    &usage.project,
                    project,
                    false,
                    cx,
                    |ui, value, _, cx| {
                        ui.settings.usage.project = value;
                        ui.settings.usage.clear_selection();
                        cx.notify();
                    },
                ),
            ))
    }

    fn usage_chart(
        &self,
        range: DateRange,
        rows: &[(&UsageRow, NaiveDate)],
        cx: &mut Context<Self>,
    ) -> Div {
        let (stride, buckets) = chart_buckets(range, rows);
        let max_tokens = buckets
            .iter()
            .map(|bucket| bucket.total)
            .max()
            .unwrap_or(1)
            .max(1);
        let label = if stride == 1 {
            "Daily tokens"
        } else {
            "Tokens over time"
        };
        let selection = self.settings.usage.selected;
        let count = buckets.len();
        let ticks = count.min(5);
        let ticks: HashSet<_> = (0..ticks)
            .map(|index| {
                if ticks < 2 {
                    0
                } else {
                    (index as f64 * (count - 1) as f64 / (ticks - 1) as f64).round() as usize
                }
            })
            .collect();
        let height = 154.;
        let scale = div()
            .font_family(MONO)
            .text_size(px(11.))
            .text_color(rgb(MUTED))
            .w(px(39.))
            .h(px(height))
            .flex_none()
            .flex()
            .flex_col()
            .items_end()
            .justify_between()
            .child(compact(max_tokens as f64))
            .child(compact(max_tokens as f64 / 2.))
            .child("0");
        let chart_lines = div()
            .absolute()
            .left_0()
            .right_0()
            .top_0()
            .h(px(height))
            .flex()
            .flex_col()
            .justify_between()
            .children((0..3).map(|_| div().h(px(1.)).bg(rgb(LINE))));
        let bars = div()
            .id("usage-chart-bars")
            .role(Role::Group)
            .aria_label("Select a date range to inspect its usage")
            .relative()
            .h(px(height))
            .px(px(3.))
            .flex()
            .gap(px(4.))
            .children(buckets.iter().enumerate().map(|(index, bucket)| {
                let active = Some(bucket.range) == selection;
                let date = bucket.range;
                let text = format!("{}: {} tokens", date.label(), number(bucket.total));
                let bar_height = (height * (bucket.total as f32 / max_tokens as f32))
                    .max(if bucket.total > 0 { 2. } else { 1. });
                let inner = div()
                    .w_full()
                    .max_w(px(60.))
                    .h(px(bar_height))
                    .rounded_t(px(3.))
                    .bg(rgb(if active {
                        ACCENT
                    } else if bucket.total > 0 {
                        0x759e8d
                    } else {
                        LINE
                    }));
                if bucket.total == 0 {
                    return div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_end()
                        .justify_center()
                        .px(px(1.))
                        .child(inner)
                        .into_any_element();
                }
                button(("usage-chart-bucket", index), text.clone(), inner)
                    .aria_selected(active)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_end()
                    .px(px(1.))
                    .rounded(px(4.))
                    .when(active, |el| el.bg(rgb(SELECTED)))
                    .tooltip(move |_, cx| cx.new(|_| ChartTooltip(text.clone())).into())
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.settings.usage.selected = (!active).then_some(date);
                        ui.settings.usage.limit = ROWS_PER_PAGE;
                        cx.notify();
                    }))
                    .into_any_element()
            }));
        let axis = div()
            .relative()
            .h(px(20.))
            .pt(px(6.))
            .text_size(px(11.))
            .font_family(MONO)
            .text_color(rgb(MUTED))
            .children(
                buckets
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| ticks.contains(index))
                    .map(|(index, bucket)| {
                        let value = bucket.range.start.format("%b %-d").to_string();
                        let left = if count == 1 {
                            0.5
                        } else {
                            index as f32 / (count - 1) as f32
                        };
                        div()
                            .absolute()
                            .left(relative(left))
                            .top(px(6.))
                            .text_align(gpui::TextAlign::Center)
                            .when(index > 0, |el| {
                                el.ml(px(if index + 1 == count { -40. } else { -20. }))
                            })
                            .child(value)
                    }),
            );
        div()
            .mt(px(24.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .mb(px(8.))
                    .child(section_title(label))
                    .child(note(range.label())),
            )
            .child(
                div().flex().gap(px(7.)).child(scale).child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .child(chart_lines)
                        .child(bars)
                        .child(axis),
                ),
            )
    }

    fn usage_breakdown(&self, rows: &[(&UsageRow, NaiveDate)], cx: &mut Context<Self>) -> Div {
        let usage = &self.settings.usage;
        let breakdown = usage.breakdown;
        let items = summarize(rows, usage.selected, breakdown, &self.data);
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .mb(px(8.))
            .child(section_title("Breakdown"))
            .when_some(usage.selected, |el, range| {
                el.child(
                    button(
                        "clear-usage-range",
                        format!("Clear selected date range: {}", range.label()),
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(range.label())
                            .child(icon("x", 14., ACCENT)),
                    )
                    .text_color(rgb(ACCENT))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.settings.usage.clear_selection();
                        cx.notify();
                    })),
                )
            });
        let tabs = div()
            .id("usage-breakdowns")
            .role(Role::Group)
            .aria_label("Group usage by")
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .pb(px(7.))
            .children(Breakdown::ALL.into_iter().enumerate().map(|(index, tab)| {
                let title = tab.title();
                button(("usage-breakdown", index), title, title)
                    .h(px(29.))
                    .text_size(px(12.))
                    .aria_selected(tab == breakdown)
                    .text_color(rgb(MUTED))
                    .when(tab == breakdown, |el| {
                        el.text_color(rgb(ACCENT))
                            .bg(rgb(SELECTED))
                            .border_1()
                            .border_color(rgb(STRONG_LINE))
                    })
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.settings.usage.breakdown = tab;
                        ui.settings.usage.limit = ROWS_PER_PAGE;
                        cx.notify();
                    }))
            }));
        div()
            .mt(px(24.))
            .child(header)
            .child(tabs)
            .when(items.is_empty(), |el| {
                el.child(note("No data for this breakdown."))
            })
            .when(!items.is_empty(), |el| {
                el.child(
                    div()
                        .id("usage-table-scroll")
                        .min_w_0()
                        .overflow_x_scroll()
                        .child(
                            div()
                                .id("usage-table")
                                .role(Role::Table)
                                .aria_label(format!(
                                    "Token usage by {}",
                                    breakdown.title().to_lowercase()
                                ))
                                .min_w(px(350.))
                                .w_full()
                                .flex()
                                .flex_col()
                                .child(table_row(
                                    "usage-table-heading",
                                    true,
                                    breakdown.title().to_owned(),
                                    None,
                                    ["Threads", "Input", "Output", "Total"].map(str::to_owned),
                                ))
                                .children(items.iter().take(usage.limit).enumerate().map(
                                    |(index, (_, entry))| {
                                        table_row(
                                            ("usage-table-row", index),
                                            false,
                                            entry.name.clone(),
                                            entry.detail.clone(),
                                            [
                                                number(entry.threads.len() as u64),
                                                number(entry.tokens.input_tokens),
                                                number(entry.tokens.output_tokens),
                                                number(entry.tokens.total_tokens),
                                            ],
                                        )
                                    },
                                )),
                        ),
                )
                .when(items.len() > usage.limit, |el| {
                    el.child(
                        button("show-more-usage", "Show more", "Show more")
                            .text_color(rgb(ACCENT))
                            .mt(px(5.))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.settings.usage.limit += ROWS_PER_PAGE;
                                cx.notify();
                            })),
                    )
                })
            })
    }
}

fn section_title(text: &'static str) -> Div {
    div()
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

fn date_input(label: &'static str, cx: &mut Context<Workspace>) -> Entity<TextInput> {
    cx.new(|cx| {
        let mut input = TextInput::new(InputMode::SingleLine, "YYYY-MM-DD", cx);
        input.set_label(label, cx);
        input
    })
}

fn filter_field(title: &'static str, field: impl IntoElement) -> Div {
    div()
        .flex_1()
        .flex_basis(px(134.))
        .min_w(px(115.))
        .max_w(px(215.))
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(note(title))
        .child(field)
}

fn usage_alert(text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    div()
        .id((ElementId::from("usage-alert"), text.clone()))
        .role(Role::Alert)
        .text_color(rgb(ERROR))
        .bg(rgb(0x392724))
        .rounded(px(6.))
        .px(px(10.))
        .py(px(6.))
        .mb(px(8.))
        .child(text)
}

fn usage_empty(loading: bool, has_data: bool) -> Div {
    let title = if loading {
        "Reading local usage…"
    } else if has_data {
        "No usage in this range"
    } else {
        "No local usage yet"
    };
    let note_text = if has_data {
        "Try another date range, account, or project."
    } else {
        "Token counts and subagents appear here after Codex records activity in a Kraiven chat."
    };
    div()
        .border_t_1()
        .border_color(rgb(LINE))
        .min_h(px(155.))
        .py(px(22.))
        .child(icon("chart-no-axes-column-increasing", 23., MUTED))
        .child(section_title(title).my(px(7.)))
        .when(!loading, |el| el.child(note(note_text)))
}

fn usage_metrics(rows: &[(&UsageRow, NaiveDate)]) -> Div {
    let mut totals = Tokens::default();
    let mut chats = HashSet::new();
    let mut agents = HashSet::new();
    for (row, _) in rows {
        accumulate(&mut totals, row.tokens);
        chats.insert(&row.chat_id);
        if row.subagent {
            agents.insert(&row.thread_id);
        }
    }
    let metric = |title, value, context| {
        div()
            .flex_1()
            .flex_basis(px(114.))
            .min_w_0()
            .child(note(title))
            .child(
                div()
                    .mt(px(4.))
                    .font_family(MONO)
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(number(value)),
            )
            .when_some(context, |el, context: String| {
                el.child(note(context).font_family(MONO).text_size(px(11.)))
            })
    };
    div()
        .py(px(14.))
        .border_y_1()
        .border_color(rgb(LINE))
        .flex()
        .flex_wrap()
        .gap_x(px(15.))
        .gap_y(px(13.))
        .child(metric("Total tokens", totals.total_tokens, None))
        .child(metric(
            "Input tokens",
            totals.input_tokens,
            Some(format!("{} cached", number(totals.cached_input_tokens))),
        ))
        .child(metric(
            "Output tokens",
            totals.output_tokens,
            Some(format!(
                "{} reasoning",
                number(totals.reasoning_output_tokens)
            )),
        ))
        .child(metric("Chats", chats.len() as u64, None))
        .child(metric("Subagents", agents.len() as u64, None))
}

fn table_row(
    id: impl Into<ElementId>,
    header: bool,
    name: String,
    detail: Option<String>,
    figures: [String; 4],
) -> Stateful<Div> {
    let role = if header {
        Role::ColumnHeader
    } else {
        Role::Cell
    };
    div()
        .id(id)
        .role(Role::Row)
        .flex()
        .items_center()
        .text_color(rgb(if header { MUTED } else { TEXT }))
        .when(header, |el| el.bg(rgb(PANEL)).text_size(px(12.)))
        .border_b_1()
        .border_color(rgb(LINE))
        .child(
            div()
                .id("usage-table-label")
                .role(if header { role } else { Role::RowHeader })
                .w(relative(0.4))
                .flex_none()
                .min_w_0()
                .px(px(8.))
                .py(px(7.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(name)
                .when_some(detail, |el, detail| {
                    el.child(
                        note(detail)
                            .mt(px(2.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::NORMAL),
                    )
                }),
        )
        .children(figures.into_iter().enumerate().map(|(i, value)| {
            div()
                .id(("usage-table-value", i))
                .role(role)
                .flex_1()
                .min_w_0()
                .px(px(8.))
                .py(px(7.))
                .text_align(gpui::TextAlign::Right)
                .text_size(px(12.))
                .when(header, |el| el.font_weight(FontWeight::SEMIBOLD))
                .when(!header, |el| {
                    el.font_family(MONO)
                        .when(i == 3, |el| el.text_color(rgb(ACCENT)))
                })
                .child(value)
        }))
}

fn chart_buckets(range: DateRange, rows: &[(&UsageRow, NaiveDate)]) -> (u64, Vec<Bucket>) {
    let days = range.end.signed_duration_since(range.start).num_days() as u64 + 1;
    let stride = days.div_ceil(30);
    let mut buckets: Vec<_> = (0..days.div_ceil(stride))
        .map(|index| {
            let offset = index * stride;
            let start = range.start + Days::new(offset);
            let end = range.start + Days::new((offset + stride - 1).min(days - 1));
            Bucket {
                range: DateRange { start, end },
                total: 0,
            }
        })
        .collect();
    for (row, date) in rows {
        let offset = date.signed_duration_since(range.start).num_days();
        if let Ok(offset) = u64::try_from(offset)
            && let Some(bucket) = buckets.get_mut((offset / stride) as usize)
        {
            bucket.total = bucket.total.saturating_add(row.tokens.total_tokens);
        }
    }
    (stride, buckets)
}

fn summarize<'a>(
    rows: &[(&'a UsageRow, NaiveDate)],
    picked: Option<DateRange>,
    breakdown: Breakdown,
    data: &core::store::Data,
) -> Vec<(String, Group<'a>)> {
    let projects: HashMap<_, _> = data
        .projects
        .iter()
        .map(|project| (project.id.as_str(), project.name.as_str()))
        .collect();
    let accounts: HashMap<_, _> = data
        .accounts
        .iter()
        .map(|account| (account.id.as_str(), account.label.as_str()))
        .collect();
    let mut groups = HashMap::<String, Group<'a>>::new();
    for &(row, date) in rows {
        if picked.is_some_and(|range| !range.contains(date)) {
            continue;
        }
        let (key, name, detail) = match breakdown {
            Breakdown::Agents if row.subagent => {
                let name = row.agent_name.as_deref().filter(|name| !name.is_empty());
                let role = row
                    .agent_role
                    .as_deref()
                    .filter(|role| !role.is_empty())
                    .map(readable_role);
                let detail = role
                    .clone()
                    .filter(|_| name.is_some())
                    .unwrap_or_else(|| "Subagent".into());
                let name = name
                    .map(str::to_owned)
                    .or(role)
                    .unwrap_or_else(|| "Codex subagent".into());
                (row.thread_id.clone(), name, Some(detail))
            }
            Breakdown::Agents => ("main".into(), "Codex".into(), Some("Main agent".into())),
            Breakdown::Projects => row.project_id.as_deref().map_or_else(
                || ("standalone".into(), "Standalone chats".into(), None),
                |id| {
                    (
                        id.to_owned(),
                        projects
                            .get(id)
                            .copied()
                            .unwrap_or("Unknown project")
                            .into(),
                        None,
                    )
                },
            ),
            Breakdown::Accounts => (
                row.account_id.clone(),
                accounts
                    .get(row.account_id.as_str())
                    .copied()
                    .unwrap_or("Unknown account")
                    .into(),
                None,
            ),
            Breakdown::Models if row.model.is_none() && row.tokens.total_tokens == 0 => continue,
            Breakdown::Models => (
                row.model.clone().unwrap_or_default(),
                row.model.clone().unwrap_or_else(|| "Unknown model".into()),
                None,
            ),
            Breakdown::Dates => (row.date.clone(), full_date(date), None),
        };
        let group = groups.entry(key).or_insert_with(|| Group {
            name,
            detail,
            ..Group::default()
        });
        accumulate(&mut group.tokens, row.tokens);
        group.threads.insert(row.thread_id.as_str());
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by(|(left_key, left), (right_key, right)| {
        if breakdown == Breakdown::Dates {
            right_key.cmp(left_key)
        } else {
            right
                .tokens
                .total_tokens
                .cmp(&left.tokens.total_tokens)
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
                .then_with(|| left_key.cmp(right_key))
        }
    });
    groups
}

fn accumulate(sum: &mut Tokens, row: Tokens) {
    sum.total_tokens = sum.total_tokens.saturating_add(row.total_tokens);
    sum.input_tokens = sum.input_tokens.saturating_add(row.input_tokens);
    sum.cached_input_tokens = sum
        .cached_input_tokens
        .saturating_add(row.cached_input_tokens);
    sum.output_tokens = sum.output_tokens.saturating_add(row.output_tokens);
    sum.reasoning_output_tokens = sum
        .reasoning_output_tokens
        .saturating_add(row.reasoning_output_tokens);
}

fn readable_role(role: &str) -> String {
    let readable = role.replace('_', " ");
    let mut chars = readable.chars();
    chars
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(chars)
        .collect()
}

fn full_date(date: NaiveDate) -> String {
    date.format("%b %-d, %Y").to_string()
}

fn number(value: u64) -> String {
    let digits = value.to_string();
    let mut formatted = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            formatted.push(',');
        }
        formatted.push(digit);
    }
    formatted
}

fn compact(value: f64) -> String {
    for (divisor, suffix) in [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "K")] {
        if value >= divisor - 0.05 * (divisor / 1000.) {
            let rounded = (10. * value / divisor).round() / 10.;
            return format!("{rounded}{suffix}");
        }
    }
    format!("{}", (value * 10.).round() / 10.)
}

struct ChartTooltip(String);

impl Render for ChartTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(rgb(CHROME))
            .border_1()
            .border_color(rgb(LINE))
            .rounded(px(5.))
            .px(px(8.))
            .py(px(4.))
            .text_size(px(12.))
            .child(self.0.clone())
    }
}
