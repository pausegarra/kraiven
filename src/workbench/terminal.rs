mod grid;

use std::{ops::Range, sync::Arc, time::Duration};

use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point as CellPoint, Side},
    selection::{Selection, SelectionType},
    term::{Config, TermMode},
    vte::ansi::{CursorShape, CursorStyle, Processor},
};
use gpui::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, FocusHandle,
    Focusable, KeyBinding, KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Role, ScrollEvent, SharedString, Subscription, Task,
    UTF16Selection, Window, canvas, div, prelude::*, px, rgb,
};
use kraiven_core::{
    AppState,
    terminal::{self, SavedCommand},
};
use tokio::sync::mpsc::{self, UnboundedSender};

use crate::{
    chat::input::{Copy, Paste, SelectAll},
    ui::{ERROR, LINE, MUTED},
};
use grid::{BACKGROUND, CellMetrics};

pub(super) fn bind_keys(cx: &mut App) {
    let context = Some("IntegratedTerminal");
    cx.bind_keys([
        KeyBinding::new("cmd-c", Copy, context),
        KeyBinding::new("cmd-v", Paste, context),
        KeyBinding::new("cmd-a", SelectAll, context),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct GridSize {
    cols: u16,
    rows: u16,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows.into()
    }
    fn screen_lines(&self) -> usize {
        self.rows.into()
    }
    fn columns(&self) -> usize {
        self.cols.into()
    }
}

#[derive(Clone)]
struct EventQueue(std::sync::Arc<std::sync::Mutex<Vec<Event>>>);

impl EventListener for EventQueue {
    fn send_event(&self, event: Event) {
        if matches!(
            event,
            Event::PtyWrite(_)
                | Event::TextAreaSizeRequest(_)
                | Event::ColorRequest(_, _)
                | Event::ClipboardStore(_, _)
                | Event::CursorBlinkingChange
        ) {
            self.0.lock().unwrap().push(event);
        }
    }
}

pub(super) struct Terminal {
    state: Arc<AppState>,
    project_id: String,
    label: String,
    focus: FocusHandle,
    focus_events: Option<[Subscription; 3]>,
    size: GridSize,
    layout: Option<(Bounds<Pixels>, CellMetrics)>,
    term: Term<EventQueue>,
    parser: Processor,
    events: EventQueue,
    launch: Option<Option<SavedCommand>>,
    session_id: Option<String>,
    writer: Option<UnboundedSender<Vec<u8>>>,
    status: Option<String>,
    failed: bool,
    running: bool,
    selecting: bool,
    last_mouse: Option<CellPoint>,
    scroll_fraction: f32,
    blink_visible: bool,
    blink_task: Option<Task<()>>,
    composition: String,
}

impl Terminal {
    pub(super) fn new(
        state: Arc<AppState>,
        project_id: String,
        label: String,
        command: Option<SavedCommand>,
        cx: &mut Context<Self>,
    ) -> Self {
        let size = GridSize { cols: 80, rows: 24 };
        let events = EventQueue(Default::default());
        let config = Config {
            scrolling_history: 5_000,
            default_cursor_style: CursorStyle {
                shape: CursorShape::Block,
                blinking: true,
            },
            ..Config::default()
        };
        let status = if command.is_some() {
            "Starting command…"
        } else {
            "Starting terminal…"
        };
        Self {
            state,
            project_id,
            label,
            focus: cx.focus_handle(),
            focus_events: None,
            size,
            layout: None,
            term: Term::new(config, &size, events.clone()),
            parser: Processor::new(),
            events,
            launch: Some(command),
            session_id: None,
            writer: None,
            status: Some(status.into()),
            failed: false,
            running: true,
            selecting: false,
            last_mouse: None,
            scroll_fraction: 0.,
            blink_visible: true,
            blink_task: None,
            composition: String::new(),
        }
    }

    pub(super) fn is_running(&self) -> bool {
        self.running
    }

    pub(super) fn close(&mut self, cx: &mut Context<Self>) {
        self.running = false;
        self.launch = None;
        self.writer = None;
        if let Some(id) = self.session_id.take() {
            let state = self.state.clone();
            cx.spawn(async move |_, _| {
                let _ = terminal::close_terminal(&state, id).await;
            })
            .detach();
        }
    }

    fn start(&mut self, run: Option<SavedCommand>, window: &Window, cx: &mut Context<Self>) {
        let state = self.state.clone();
        let project_id = self.project_id.clone();
        let size = self.size;
        let command = run.is_some();
        cx.spawn_in(window, async move |this, cx| {
            let id = match terminal::start_terminal(&state, project_id, size.cols, size.rows, run)
                .await
            {
                Ok(id) => id,
                Err(error) => {
                    this.update(cx, |this, cx| this.end(Err(error), cx)).ok();
                    return;
                }
            };
            let (writer, mut writes) = mpsc::unbounded_channel();
            let started = this
                .update(cx, |this, cx| {
                    if !this.running {
                        return false;
                    }
                    this.status = command.then(|| "Running…".into());
                    this.session_id = Some(id.clone());
                    this.writer = Some(writer);
                    if this.size != size {
                        this.resize_session();
                    }
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !started {
                let _ = terminal::close_terminal(&state, id).await;
                return;
            }
            let write_state = state.clone();
            let write_id = id.clone();
            let write_view = this.clone();
            let _output = cx.spawn(async move |cx| {
                while let Some(bytes) = writes.recv().await {
                    if let Err(error) =
                        terminal::write_terminal(&write_state, write_id.clone(), bytes).await
                    {
                        write_view
                            .update(cx, |this, cx| {
                                this.error(error);
                                cx.notify();
                            })
                            .ok();
                        break;
                    }
                }
            });
            let mut parsed = 0;
            let result = loop {
                match terminal::read_terminal(&state, id.clone()).await {
                    Ok(bytes) if bytes.is_empty() => {
                        break if command {
                            terminal::terminal_exit(&state, id.clone())
                                .await
                                .map(|status| {
                                    if let Some(signal) = status.signal {
                                        format!("Command interrupted ({signal}).")
                                    } else {
                                        match status.code {
                                            0 => "Command completed.".into(),
                                            130 => "Command interrupted.".into(),
                                            code => {
                                                format!("Command failed with exit code {code}.")
                                            }
                                        }
                                    }
                                })
                        } else {
                            Ok("Terminal session ended.".into())
                        };
                    }
                    Ok(bytes) => {
                        parsed += bytes.len();
                        if this
                            .update(cx, |this, cx| this.receive(&bytes, cx))
                            .is_err()
                        {
                            break Ok(String::new());
                        }
                        if parsed >= 256 * 1024 {
                            parsed = 0;
                            cx.background_executor()
                                .timer(Duration::from_millis(1))
                                .await;
                        }
                    }
                    Err(error) => break Err(error),
                }
            };
            this.update(cx, |this, cx| this.end(result, cx)).ok();
            let _ = terminal::close_terminal(&state, id).await;
        })
        .detach();
    }

    fn end(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        if self.running {
            self.running = false;
            self.session_id = None;
            self.writer = None;
            match result {
                Ok(status) => {
                    self.failed = status.starts_with("Command failed");
                    self.status = Some(status);
                }
                Err(error) => self.error(error),
            }
            cx.notify();
        }
    }

    fn error(&mut self, error: String) {
        self.failed = true;
        self.status = Some(error);
    }

    fn receive(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.parser.advance(&mut self.term, bytes);
        let events = std::mem::take(&mut *self.events.0.lock().unwrap());
        for event in events {
            match event {
                Event::PtyWrite(text) => self.write(text.into_bytes()),
                Event::TextAreaSizeRequest(format) => {
                    let (_, metrics) = self.layout.unwrap_or_default();
                    self.write(
                        format(WindowSize {
                            num_cols: self.size.cols,
                            num_lines: self.size.rows,
                            cell_width: f32::from(metrics.width) as u16,
                            cell_height: f32::from(metrics.height) as u16,
                        })
                        .into_bytes(),
                    );
                }
                Event::ColorRequest(index, format) => {
                    let color = grid::terminal_color(self.term.colors(), index);
                    self.write(format(color).into_bytes());
                }
                Event::ClipboardStore(_, text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text))
                }
                Event::CursorBlinkingChange => self.blink_visible = true,
                _ => {}
            }
        }
        cx.notify();
    }

    fn write(&mut self, bytes: Vec<u8>) {
        if let Some(writer) = &self.writer {
            let _ = writer.send(bytes);
        }
    }

    fn send(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if self.writer.is_none() || bytes.is_empty() {
            return;
        }
        if self.term.grid().display_offset() != 0 {
            self.term.scroll_display(Scroll::Bottom);
        }
        self.term.selection = None;
        self.blink_visible = true;
        self.write(bytes);
        cx.notify();
    }

    fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.replace("\r\n", "\n");
        let text = if self.term.mode().contains(TermMode::BRACKETED_PASTE) {
            format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
        } else {
            text.replace('\n', "\r")
        };
        self.send(text.into_bytes(), cx);
    }

    fn visible_text(&self) -> String {
        let offset = self.term.grid().display_offset() as i32;
        self.term
            .bounds_to_string(
                CellPoint::new(Line(-offset), Column(0)),
                CellPoint::new(
                    Line(i32::from(self.size.rows) - 1 - offset),
                    self.term.last_column(),
                ),
            )
            .trim_end()
            .to_owned()
    }

    fn update_focus(&mut self, focused: bool, cx: &mut Context<Self>) {
        if self.term.is_focused != focused {
            self.term.is_focused = focused;
            if self.term.mode().contains(TermMode::FOCUS_IN_OUT) {
                self.write(if focused { b"\x1b[I" } else { b"\x1b[O" }.to_vec());
            }
            self.blink_visible = true;
            cx.notify();
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(selected) = self.term.selection_to_string() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.paste_text(&text, cx);
        }
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        let mut selection = Selection::new(
            SelectionType::Lines,
            CellPoint::new(self.term.topmost_line(), Column(0)),
            Side::Left,
        );
        selection.update(
            CellPoint::new(self.term.bottommost_line(), self.term.last_column()),
            Side::Right,
        );
        self.term.selection = Some(selection);
        cx.notify();
    }

    fn resize_session(&mut self) {
        if let Some(id) = &self.session_id
            && let Err(error) =
                terminal::resize_terminal(&self.state, id.clone(), self.size.cols, self.size.rows)
        {
            self.error(error);
        }
    }

    fn layout(
        &mut self,
        bounds: Bounds<Pixels>,
        metrics: CellMetrics,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.layout = Some((bounds, metrics));
        if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
            return;
        }
        let size = GridSize {
            cols: (f32::from(bounds.size.width / metrics.width).floor() as u16).clamp(2, 1024),
            rows: (f32::from(bounds.size.height / metrics.height).floor() as u16).clamp(1, 512),
        };
        if size != self.size {
            self.size = size;
            self.term.resize(size);
            self.resize_session();
        }
        if let Some(command) = self.launch.take() {
            self.start(command, window, cx);
        }
        if self.focus.is_focused(window)
            && self.running
            && self.term.cursor_style().blinking
            && self.blink_task.is_none()
        {
            let timer = cx.background_executor().timer(Duration::from_millis(530));
            self.blink_task = Some(cx.spawn(async move |this, cx| {
                timer.await;
                this.update(cx, |this, cx| {
                    this.blink_task = None;
                    this.blink_visible = !this.blink_visible;
                    cx.notify();
                })
                .ok();
            }));
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.platform || (key.key == "enter" && !self.composition.is_empty()) {
            return;
        }
        if let Some(bytes) = terminal_keys(key, *self.term.mode()) {
            self.send(bytes, cx);
            cx.stop_propagation();
        }
    }

    fn position(&self, position: Point<Pixels>) -> Option<(CellPoint, Side)> {
        let (bounds, metrics) = self.layout?;
        let col = f32::from((position.x - bounds.origin.x) / metrics.width);
        let row = f32::from((position.y - bounds.origin.y) / metrics.height).floor() as i32;
        let side = if col.fract() >= 0.5 {
            Side::Right
        } else {
            Side::Left
        };
        let column = (col.floor() as usize).min(self.size.cols as usize - 1);
        let line = row.clamp(0, i32::from(self.size.rows).saturating_sub(1))
            - self.term.grid().display_offset() as i32;
        Some((CellPoint::new(Line(line), Column(column)), side))
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let Some((point, side)) = self.position(event.position) else {
            return;
        };
        if event.modifiers.platform
            && event.button == MouseButton::Left
            && let Some(link) = self.term.grid()[point].hyperlink()
        {
            if let Err(error) = kraiven_core::open_web_link(&self.state, link.uri().to_string()) {
                self.error(error);
                cx.notify();
            }
            return;
        }
        if !event.modifiers.shift && self.term.mode().intersects(TermMode::MOUSE_MODE) {
            self.report_mouse(point, mouse_button(event.button), event.modifiers, false);
        } else if event.button == MouseButton::Left {
            let kind = match event.click_count {
                2 => SelectionType::Semantic,
                3.. => SelectionType::Lines,
                _ if event.modifiers.alt => SelectionType::Block,
                _ => SelectionType::Simple,
            };
            self.selecting = true;
            let mut selection = Selection::new(kind, point, side);
            if kind != SelectionType::Simple {
                selection.include_all();
            }
            self.term.selection = Some(selection);
            cx.notify();
        }
        cx.stop_propagation();
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.selecting = false;
            self.select_to(event.position, cx);
        } else if !event.modifiers.shift
            && self.term.mode().intersects(TermMode::MOUSE_MODE)
            && let Some((point, _)) = self.position(event.position)
        {
            self.report_mouse(point, mouse_button(event.button), event.modifiers, true);
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && event.dragging() {
            self.select_to(event.position, cx);
        } else if !event.modifiers.shift {
            let mode = *self.term.mode();
            let report = mode.contains(TermMode::MOUSE_MOTION)
                || (mode.contains(TermMode::MOUSE_DRAG) && event.pressed_button.is_some());
            if report
                && let Some((point, _)) = self.position(event.position)
                && self.last_mouse != Some(point)
            {
                self.last_mouse = Some(point);
                self.report_mouse(
                    point,
                    32 + event.pressed_button.map(mouse_button).unwrap_or(3),
                    event.modifiers,
                    false,
                );
            }
        }
    }

    fn select_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some((point, side)) = self.position(position)
            && let Some(selection) = &mut self.term.selection
        {
            selection.update(point, side);
            cx.notify();
        }
    }

    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (_, metrics) = self.layout.unwrap_or_default();
        self.scroll_fraction +=
            f32::from(event.delta.pixel_delta(metrics.height).y / metrics.height);
        let lines = self.scroll_fraction.trunc() as i32;
        self.scroll_fraction -= lines as f32;
        if lines == 0 {
            return;
        }
        let mode = *self.term.mode();
        if !event.modifiers.shift && mode.intersects(TermMode::MOUSE_MODE) {
            if let Some((point, _)) = self.position(event.position) {
                for _ in 0..lines.unsigned_abs().min(64) {
                    self.report_mouse(
                        point,
                        if lines > 0 { 64 } else { 65 },
                        event.modifiers,
                        false,
                    );
                }
            }
        } else if !event.modifiers.shift
            && mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL)
        {
            let key = if lines > 0 { b'A' } else { b'B' };
            self.write([b'\x1b', b'O', key].repeat(lines.unsigned_abs().min(64) as usize));
        } else {
            self.term.scroll_display(Scroll::Delta(lines));
            cx.notify();
        }
        cx.stop_propagation();
    }

    fn report_mouse(&mut self, point: CellPoint, button: u8, mods: Modifiers, released: bool) {
        if point.line.0 < 0 {
            return;
        }
        let x = point.column.0 + 1;
        let y = point.line.0 + 1;
        let mods = u8::from(mods.shift) * 4 + u8::from(mods.alt) * 8 + u8::from(mods.control) * 16;
        if self.term.mode().contains(TermMode::SGR_MOUSE) {
            let end = if released { 'm' } else { 'M' };
            self.write(format!("\x1b[<{};{x};{y}{end}", button + mods).into_bytes());
        } else {
            let button = if released { 3 } else { button };
            if self.term.mode().contains(TermMode::UTF8_MOUSE) {
                if let (Some(x), Some(y)) =
                    (char::from_u32(x as u32 + 32), char::from_u32(y as u32 + 32))
                {
                    self.write(
                        format!("\x1b[M{}{x}{y}", char::from(button + mods + 32)).into_bytes(),
                    );
                }
            } else if x < 224 && y < 224 {
                self.write(vec![
                    27,
                    b'[',
                    b'M',
                    button + mods + 32,
                    x as u8 + 32,
                    y as u8 + 32,
                ]);
            }
        }
    }
}

fn mouse_button(button: MouseButton) -> u8 {
    match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
        _ => 3,
    }
}

fn terminal_keys(key: &gpui::Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let mods = key.modifiers;
    let modifier = 1 + u8::from(mods.shift) + 2 * u8::from(mods.alt) + 4 * u8::from(mods.control);
    let name = key.key.as_str();
    let cursor = match name {
        "up" => Some('A'),
        "down" => Some('B'),
        "right" => Some('C'),
        "left" => Some('D'),
        "end" => Some('F'),
        "home" => Some('H'),
        "f1" => Some('P'),
        "f2" => Some('Q'),
        "f3" => Some('R'),
        "f4" => Some('S'),
        _ => None,
    };
    if let Some(cursor) = cursor {
        return Some(if modifier > 1 {
            format!("\x1b[1;{modifier}{cursor}").into_bytes()
        } else if mode.contains(TermMode::APP_CURSOR) || matches!(cursor, 'P'..='S') {
            vec![27, b'O', cursor as u8]
        } else {
            vec![27, b'[', cursor as u8]
        });
    }
    let numbered = match name {
        "insert" => 2,
        "delete" => 3,
        "pageup" => 5,
        "pagedown" => 6,
        "f5" => 15,
        "f6" => 17,
        "f7" => 18,
        "f8" => 19,
        "f9" => 20,
        "f10" => 21,
        "f11" => 23,
        "f12" => 24,
        _ => 0,
    };
    if numbered != 0 {
        return Some(
            if modifier == 1 {
                format!("\x1b[{numbered}~")
            } else {
                format!("\x1b[{numbered};{modifier}~")
            }
            .into_bytes(),
        );
    }
    let ascii = match name {
        "enter" => Some(b'\r'),
        "escape" => Some(27),
        "backspace" if mods.control => Some(8),
        "backspace" => Some(127),
        "tab" if mods.shift => return Some(b"\x1b[Z".to_vec()),
        "tab" => Some(b'\t'),
        "space" if mods.control => Some(0),
        name if mods.control => match name.as_bytes() {
            [ch @ (b'a'..=b'z' | b'A'..=b'Z' | b'@'..=b'_')] => Some(*ch & 31),
            [b' ' | b'2'] => Some(0),
            [b'3'] => Some(27),
            [b'4'] => Some(28),
            [b'5'] => Some(29),
            [b'6'] => Some(30),
            [b'7' | b'/'] => Some(31),
            [b'8' | b'?'] => Some(127),
            _ => None,
        },
        _ => None,
    };
    let mut bytes = ascii.map(|byte| vec![byte])?;
    if mods.alt {
        bytes.insert(0, 27);
    }
    Some(bytes)
}

impl Focusable for Terminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_events.is_none() {
            let focus = cx.on_focus(&self.focus, window, |this, window, cx| {
                this.update_focus(window.is_window_active(), cx);
            });
            let blur = cx.on_blur(&self.focus, window, |this, _, cx| {
                this.update_focus(false, cx)
            });
            let activation = cx.observe_window_activation(window, |this, window, cx| {
                this.update_focus(
                    window.is_window_active() && this.focus.is_focused(window),
                    cx,
                );
            });
            self.focus_events = Some([focus, blur, activation]);
        }
        let view = cx.entity();
        let input = view.clone();
        let focus = self.focus.clone();
        div()
            .id("integrated-terminal")
            .role(Role::Terminal)
            .aria_label(SharedString::from(self.label.clone()))
            .aria_value(self.visible_text())
            .key_context("IntegratedTerminal")
            .track_focus(&self.focus)
            .tab_stop(true)
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(rgb(BACKGROUND))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::select_all))
            .on_key_down(cx.listener(Self::key_down))
            .child(
                div()
                    .id("terminal-screen")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .m(px(8.))
                    .overflow_hidden()
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                    .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
                    .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
                    .on_mouse_up(MouseButton::Right, cx.listener(Self::mouse_up))
                    .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
                    .on_mouse_move(cx.listener(Self::mouse_move))
                    .on_scroll(cx.listener(Self::scroll))
                    .child(
                        canvas(
                            move |bounds, window, cx| {
                                view.update(cx, |terminal, cx| {
                                    let metrics = CellMetrics::measure(window);
                                    terminal.layout(bounds, metrics, window, cx);
                                    let focused = terminal.focus.is_focused(window)
                                        && window.is_window_active();
                                    grid::prepare(
                                        &terminal.term,
                                        metrics,
                                        focused,
                                        !terminal.term.cursor_style().blinking
                                            || terminal.blink_visible,
                                        &terminal.composition,
                                        window,
                                    )
                                })
                            },
                            move |bounds, frame, window, cx| {
                                if focus.is_focused(window) {
                                    window.handle_input(
                                        &focus,
                                        ElementInputHandler::new(bounds, input),
                                        cx,
                                    );
                                }
                                frame.paint(bounds, window, cx);
                            },
                        )
                        .size_full(),
                    ),
            )
            .when_some(self.status.clone(), |el, status| {
                el.child(
                    div()
                        .id("terminal-status")
                        .role(Role::Status)
                        .flex_shrink_0()
                        .px(px(10.))
                        .py(px(6.))
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .text_color(rgb(if self.failed { ERROR } else { MUTED }))
                        .child(status),
                )
            })
    }
}

impl EntityInputHandler for Terminal {
    fn paste(&mut self, item: ClipboardItem, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = item.text() {
            self.paste_text(&text, cx);
        }
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.composition.encode_utf16().collect::<Vec<_>>();
        let start = range.start.min(text.len());
        let end = range.end.clamp(start, text.len());
        *actual = Some(start..end);
        Some(String::from_utf16_lossy(&text[start..end]))
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let position = self.composition.encode_utf16().count();
        Some(UTF16Selection {
            range: position..position,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.composition.is_empty()).then(|| 0..self.composition.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let text = std::mem::take(&mut self.composition);
        self.send(text.into_bytes(), cx);
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composition.clear();
        self.send(text.as_bytes().to_vec(), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composition = text.to_owned();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (bounds, metrics) = self.layout?;
        let content = self.term.renderable_content();
        let cursor = content.cursor.point;
        Some(Bounds {
            origin: bounds.origin
                + gpui::point(
                    metrics.width * cursor.column.0 as f32,
                    metrics.height * (cursor.line.0 + content.display_offset as i32) as f32,
                ),
            size: gpui::size(metrics.width, metrics.height),
        })
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.composition.encode_utf16().count())
    }
}
