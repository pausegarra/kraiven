use std::ops::Range;

use gpui::{prelude::*, *};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use super::*;

#[derive(Default)]
struct Rich {
    text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, String)>,
}

impl Rich {
    fn push(&mut self, text: &str, style: HighlightStyle, target: Option<&str>) {
        let start = self.text.len();
        self.text.push_str(text);
        let end = self.text.len();
        if start == end {
            return;
        }
        if style != HighlightStyle::default() {
            self.highlights.push((start..end, style));
        }
        if let Some(target) = target {
            self.links.push((start..end, target.into()));
        }
    }
}

enum Block {
    Text {
        content: Rich,
        heading: bool,
        quote: bool,
        indent: usize,
    },
    Code(String),
    Table(Vec<Vec<Rich>>),
    Image {
        source: String,
        alt: String,
    },
    Rule,
}

#[derive(Default)]
struct Markdown {
    blocks: Vec<Block>,
    current: Rich,
    heading: bool,
    quote: usize,
    lists: Vec<Option<u64>>,
    emphasis: usize,
    strong: usize,
    strike: usize,
    link: Option<String>,
    image: Option<(String, String)>,
    code: Option<String>,
    table: Option<Vec<Vec<Rich>>>,
    row: Vec<Rich>,
}

impl Markdown {
    fn flush(&mut self) {
        if self.current.text.is_empty() || self.table.is_some() {
            return;
        }
        self.blocks.push(Block::Text {
            content: std::mem::take(&mut self.current),
            heading: self.heading,
            quote: self.quote > 0,
            indent: self.lists.len(),
        });
    }

    fn text(&mut self, text: &str, code: bool) {
        if let Some((_, alt)) = &mut self.image {
            alt.push_str(text);
            return;
        }
        if let Some(source) = &mut self.code {
            source.push_str(text);
            return;
        }
        let mut style = HighlightStyle::default();
        if self.strong > 0 {
            style.font_weight = Some(FontWeight::BOLD);
        }
        if self.emphasis > 0 {
            style.font_style = Some(FontStyle::Italic);
        }
        if self.strike > 0 {
            style.strikethrough = Some(StrikethroughStyle {
                color: None,
                thickness: px(1.),
            });
        }
        if code {
            style.color = Some(rgb(ACCENT).into());
            style.background_color = Some(rgb(CONTROL).into());
        }
        let target = self.link.as_deref().filter(|url| parse_link(url).is_some());
        if target.is_some() {
            style.color = Some(rgb(ACCENT).into());
            style.underline = Some(UnderlineStyle {
                color: style.color,
                thickness: px(1.),
                wavy: false,
            });
        }
        self.current.push(text, style, target);
    }

    fn read(mut self, text: &str) -> Vec<Block> {
        let options = Options::ENABLE_TABLES
            | Options::ENABLE_GFM
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_FOOTNOTES;
        for event in Parser::new_ext(text, options) {
            match event {
                Event::Start(Tag::Heading { .. }) => {
                    self.flush();
                    self.heading = true;
                }
                Event::End(TagEnd::Heading(_)) => {
                    self.flush();
                    self.heading = false;
                }
                Event::End(TagEnd::Paragraph | TagEnd::Item) => self.flush(),
                Event::Start(Tag::List(start)) => {
                    self.flush();
                    self.lists.push(start);
                }
                Event::End(TagEnd::List(_)) => {
                    self.flush();
                    self.lists.pop();
                }
                Event::Start(Tag::Item) => {
                    let marker = if let Some(Some(counter)) = self.lists.last_mut() {
                        let marker = format!("{counter}.  ");
                        *counter += 1;
                        marker
                    } else {
                        "•  ".to_owned()
                    };
                    self.text(&marker, false);
                }
                Event::Start(Tag::BlockQuote(_)) => {
                    self.flush();
                    self.quote += 1;
                }
                Event::End(TagEnd::BlockQuote(_)) => {
                    self.flush();
                    self.quote = self.quote.saturating_sub(1);
                }
                Event::Start(Tag::CodeBlock(_)) => {
                    self.flush();
                    self.code = Some(String::new());
                }
                Event::End(TagEnd::CodeBlock) => {
                    if let Some(text) = self.code.take() {
                        self.blocks
                            .push(Block::Code(text.trim_end_matches('\n').to_owned()));
                    }
                }
                Event::Start(Tag::Strong) => self.strong += 1,
                Event::End(TagEnd::Strong) => self.strong = self.strong.saturating_sub(1),
                Event::Start(Tag::Emphasis) => self.emphasis += 1,
                Event::End(TagEnd::Emphasis) => self.emphasis = self.emphasis.saturating_sub(1),
                Event::Start(Tag::Strikethrough) => self.strike += 1,
                Event::End(TagEnd::Strikethrough) => self.strike = self.strike.saturating_sub(1),
                Event::Start(Tag::Link { dest_url, .. }) => {
                    let suffix = dest_url
                        .split(['?', '#'])
                        .next()
                        .unwrap_or_default()
                        .to_lowercase();
                    let picture = [".png", ".jpeg", ".jpg", ".gif", ".webp"]
                        .iter()
                        .any(|extension| suffix.ends_with(extension))
                        && (images::valid_remote(&dest_url)
                            || local_image_path(&dest_url).is_some());
                    if picture && self.table.is_none() {
                        self.flush();
                        self.image = Some((dest_url.into_string(), String::new()));
                    } else {
                        self.link = Some(dest_url.into_string());
                    }
                }
                Event::End(TagEnd::Link) => {
                    self.link = None;
                    if let Some((source, alt)) = self.image.take() {
                        self.blocks.push(Block::Image { source, alt });
                    }
                }
                Event::Start(Tag::Image { dest_url, .. }) => {
                    if self.table.is_none() {
                        self.flush();
                        self.image = Some((dest_url.into_string(), String::new()));
                    }
                }
                Event::End(TagEnd::Image) => {
                    if let Some((source, alt)) = self.image.take() {
                        self.blocks.push(Block::Image { source, alt });
                    }
                }
                Event::Start(Tag::Table(_)) => {
                    self.flush();
                    self.table = Some(Vec::new());
                }
                Event::End(TagEnd::TableCell) => self.row.push(std::mem::take(&mut self.current)),
                Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                    if let Some(table) = self.table.as_mut() {
                        table.push(std::mem::take(&mut self.row));
                    }
                }
                Event::End(TagEnd::Table) => {
                    if let Some(rows) = self.table.take() {
                        self.blocks.push(Block::Table(rows));
                    }
                }
                Event::Text(text) => self.text(&text, false),
                Event::Code(text) => self.text(&text, true),
                Event::SoftBreak => self.text(" ", false),
                Event::HardBreak => self.text("\n", false),
                Event::TaskListMarker(checked) => {
                    self.text(if checked { "☑  " } else { "☐  " }, false)
                }
                Event::FootnoteReference(label) => self.text(&format!("[{label}]"), false),
                Event::Rule => {
                    self.flush();
                    self.blocks.push(Block::Rule);
                }
                _ => {}
            }
        }
        self.flush();
        self.blocks
    }
}

enum Link {
    Web,
    File {
        path: String,
        line: Option<usize>,
        column: Option<usize>,
    },
}

fn web_link(url: &str) -> bool {
    for scheme in ["https://", "http://"] {
        if url
            .get(..scheme.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
        {
            return url[scheme.len()..]
                .split(['/', '?', '#'])
                .next()
                .is_some_and(|host| {
                    !host.is_empty() && !host.contains('@') && !host.contains('\\')
                });
        }
    }
    false
}

fn decode_percent(path: &str) -> Option<String> {
    let mut result = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(value) = bytes.next() {
        let byte = if value == b'%' {
            (bytes.next()? as char).to_digit(16)? as u8 * 16
                + (bytes.next()? as char).to_digit(16)? as u8
        } else {
            value
        };
        if byte == 0 {
            return None;
        }
        result.push(byte);
    }
    let path = String::from_utf8(result).ok()?;
    (!path.is_empty() && !path.starts_with("//")).then_some(path)
}

pub(super) fn local_image_path(path: &str) -> Option<String> {
    if path.starts_with("file://") {
        let value = path
            .strip_prefix("file://localhost/")
            .map(|path| format!("/{path}"))
            .or_else(|| {
                path.strip_prefix("file://")
                    .filter(|path| path.starts_with('/'))
                    .map(str::to_owned)
            })?;
        return decode_percent(&value);
    }
    if path
        .split('/')
        .next()
        .is_some_and(|part| part.contains(':'))
    {
        return None;
    }
    decode_percent(path)
}

fn parse_link(target: &str) -> Option<Link> {
    if web_link(target) {
        return Some(Link::Web);
    }
    let number = |value: &str| value.parse::<usize>().ok().filter(|number| *number > 0);
    let mut path = target;
    let mut line = None;
    let mut column = None;
    if let Some((left, suffix)) = path.rsplit_once('#')
        && let Some(suffix) = suffix.strip_prefix(['L', 'l'])
    {
        let (first, last) = suffix.split_once(['C', 'c']).unwrap_or((suffix, "1"));
        line = number(first);
        column = number(last);
        path = left;
    } else if let Some((left, suffix)) = path.rsplit_once(':')
        && let Some(value) = number(suffix)
    {
        path = left;
        line = Some(value);
        column = Some(1);
        if let Some((left, suffix)) = path.rsplit_once(':')
            && let Some(value) = number(suffix)
        {
            path = left;
            column = line;
            line = Some(value);
        }
    }
    if path.starts_with(['#', '?']) {
        return None;
    }
    let path = local_image_path(path)?;
    Some(Link::File { path, line, column })
}

impl Conversation {
    pub(super) fn open_link(&mut self, target: &str, cx: &mut Context<Self>) {
        match parse_link(target) {
            Some(Link::Web) => {
                if let Err(error) = kraiven_core::open_web_link(&self.state, target.to_owned()) {
                    self.report(error, cx);
                }
            }
            Some(Link::File { path, line, column }) => {
                if let Some((_, root)) = &self.folder
                    && let Some(path) = images::relative_file(root, &path)
                {
                    cx.emit(ConversationEvent::OpenFile { path, line, column });
                } else {
                    self.report(
                        if path.starts_with('/') {
                            "This file is outside the current workspace.".into()
                        } else {
                            "This link does not point to a file in the current workspace.".into()
                        },
                        cx,
                    );
                }
            }
            None => {}
        }
    }

    fn rich_text(&mut self, id: String, rich: Rich, cx: &mut Context<Self>) -> Entity<TextInput> {
        let entity = self.selections.entry(id).or_insert_with(|| {
            let entity = cx.new(|cx| TextInput::new(InputMode::ReadOnly, "", cx));
            cx.subscribe(&entity, |this, _, event, cx| {
                if let super::input::InputEvent::Link(url) = event {
                    this.open_link(url, cx);
                }
            })
            .detach();
            entity
        });
        entity.update(cx, |view, cx| {
            view.set_value(rich.text, cx);
            view.set_rich(rich.highlights, rich.links, cx);
        });
        entity.clone()
    }

    pub(super) fn read_only(
        &mut self,
        id: String,
        text: String,
        cx: &mut Context<Self>,
    ) -> Entity<TextInput> {
        self.rich_text(
            id,
            Rich {
                text,
                ..Rich::default()
            },
            cx,
        )
    }

    pub(super) fn render_markdown(
        &mut self,
        id: &str,
        value: &str,
        color: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let blocks = Markdown::default().read(value);
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .max_w(px(560.))
            .gap(px(9.))
            .text_color(rgb(color))
            .text_size(px(13.))
            .line_height(px(20.5))
            .children(blocks.into_iter().enumerate().map(|(index, block)| {
                let key = format!("{id}-markdown-{index}");
                match block {
                    Block::Text {
                        content,
                        heading,
                        quote,
                        indent,
                    } => div()
                        .id(SharedString::from(key.clone()))
                        .min_w_0()
                        .pl(px((indent as f32 * 15.) + if quote { 12. } else { 0. }))
                        .when(heading, |element| {
                            element
                                .pt(px(4.))
                                .text_size(px(15.))
                                .line_height(px(22.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .role(gpui::accesskit::Role::Heading)
                        })
                        .when(quote, |element| {
                            element
                                .border_l_2()
                                .border_color(rgb(LINE))
                                .text_color(rgb(MUTED))
                        })
                        .child(self.rich_text(key, content, cx))
                        .into_any_element(),
                    Block::Code(text) => {
                        let copy = text.clone();
                        div()
                            .id(SharedString::from(key.clone()))
                            .relative()
                            .bg(rgb(RAIL))
                            .rounded(px(6.))
                            .px(px(11.))
                            .py(px(8.))
                            .font_family(MONO)
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(rgb(TEXT))
                            .child(self.read_only(key, text, cx))
                            .child(
                                icon_button("copy-code", "Copy code", "copy", MUTED)
                                    .absolute()
                                    .right(px(2.))
                                    .top(px(2.))
                                    .size(px(25.))
                                    .bg(rgb(RAIL))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy.clone(),
                                        ))
                                    }),
                            )
                            .into_any_element()
                    }
                    Block::Table(rows) => {
                        let count = rows.iter().map(Vec::len).max().unwrap_or(1);
                        let grid = div().min_w(px(count as f32 * 118.)).w_full().children(
                            rows.into_iter().enumerate().map(|(row, cells)| {
                                div()
                                    .flex()
                                    .w_full()
                                    .border_color(rgb(LINE))
                                    .when(row > 0, |row| row.border_t_1())
                                    .bg(rgb(if row == 0 {
                                        CONTROL
                                    } else if row % 2 == 0 {
                                        PANEL
                                    } else {
                                        CANVAS
                                    }))
                                    .when(row == 0, |row| row.font_weight(FontWeight::SEMIBOLD))
                                    .children(cells.into_iter().enumerate().map(
                                        |(column, content)| {
                                            div()
                                                .flex_1()
                                                .min_w(px(118.))
                                                .border_color(rgb(LINE))
                                                .when(column > 0, |cell| cell.border_l_1())
                                                .px(px(10.))
                                                .py(px(6.))
                                                .child(self.rich_text(
                                                    format!("{key}-{row}-{column}"),
                                                    content,
                                                    cx,
                                                ))
                                        },
                                    ))
                            }),
                        );
                        div()
                            .id(SharedString::from(key))
                            .role(gpui::accesskit::Role::Table)
                            .aria_label("Table")
                            .tab_stop(true)
                            .w_full()
                            .min_w_0()
                            .rounded(px(6.))
                            .overflow_x_scroll()
                            .border_1()
                            .border_color(rgb(LINE))
                            .child(grid)
                            .into_any_element()
                    }
                    Block::Image { source, alt } => self.image_card(
                        &key,
                        &source,
                        if alt.is_empty() {
                            "Image from Codex"
                        } else {
                            &alt
                        },
                        false,
                        cx,
                    ),
                    Block::Rule => div().h(px(1.)).bg(rgb(LINE)).into_any_element(),
                }
            }))
            .into_any_element()
    }
}
