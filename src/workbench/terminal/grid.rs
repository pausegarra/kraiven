use alacritty_terminal::{
    Term,
    event::EventListener,
    term::{cell::Flags, color::Colors},
    vte::ansi::{Color, CursorShape, NamedColor, Rgb},
};
use gpui::{
    App, Bounds, FontStyle, FontWeight, Pixels, Point, ShapedLine, StrikethroughStyle, TextAlign,
    TextRun, UnderlineStyle, Window, fill, font, point, px, rgb, size,
};

use crate::ui::{ACCENT, CHROME, MONO, TEXT};

pub(super) const BACKGROUND: u32 = CHROME;
const FONT_SIZE: Pixels = px(13.);
const LINE_HEIGHT: Pixels = px(16.);

const ANSI: [u32; 16] = [
    0x2e3436, 0xcc0000, 0x4e9a06, 0xc4a000, 0x3465a4, 0x75507b, 0x06989a, 0xd3d7cf, 0x555753,
    0xef2929, 0x8ae234, 0xfce94f, 0x729fcf, 0xad7fa8, 0x34e2e2, 0xeeeeec,
];

#[derive(Clone, Copy)]
pub(super) struct CellMetrics {
    pub(super) width: Pixels,
    pub(super) height: Pixels,
}

impl Default for CellMetrics {
    fn default() -> Self {
        Self {
            width: px(8.),
            height: LINE_HEIGHT,
        }
    }
}

impl CellMetrics {
    pub(super) fn measure(window: &Window) -> Self {
        let system = window.text_system();
        let id = system.resolve_font(&font(MONO));
        let width = system
            .advance(id, FONT_SIZE, 'M')
            .map(|advance| advance.width)
            .unwrap_or(px(8.));
        Self {
            width: width.max(px(1.)),
            height: LINE_HEIGHT,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Decoration {
    fg: u32,
    underline: Option<u32>,
    bold: bool,
    italic: bool,
    wavy: bool,
    double: bool,
    strike: bool,
}

impl Decoration {
    fn shape(self, text: String, force_width: Option<Pixels>, window: &Window) -> ShapedLine {
        let mut face = font(MONO);
        if self.bold {
            face.weight = FontWeight::BOLD;
        }
        if self.italic {
            face.style = FontStyle::Italic;
        }
        let run = TextRun {
            len: text.len(),
            font: face,
            color: rgb(self.fg).into(),
            background_color: None,
            underline: self.underline.map(|color| UnderlineStyle {
                thickness: px(if self.double { 2. } else { 1. }),
                color: Some(rgb(color).into()),
                wavy: self.wavy,
            }),
            strikethrough: self.strike.then(|| StrikethroughStyle {
                thickness: px(1.),
                color: None,
            }),
        };
        window
            .text_system()
            .shape_line(text.into(), FONT_SIZE, &[run], force_width)
    }
}

struct GlyphRun {
    origin: Point<Pixels>,
    line: ShapedLine,
}

struct PendingRun {
    origin: Point<Pixels>,
    decoration: Decoration,
    text: String,
    next_column: usize,
}

struct Background {
    bounds: Bounds<Pixels>,
    color: u32,
}

pub(super) struct Frame {
    metrics: CellMetrics,
    background: u32,
    rectangles: Vec<Background>,
    glyphs: Vec<GlyphRun>,
    pending: Option<PendingRun>,
    composition: Option<GlyphRun>,
}

impl Frame {
    fn flush(&mut self, window: &Window) {
        if let Some(run) = self.pending.take() {
            let line = run
                .decoration
                .shape(run.text, Some(self.metrics.width), window);
            self.glyphs.push(GlyphRun {
                origin: run.origin,
                line,
            });
        }
    }

    fn background(&mut self, origin: Point<Pixels>, color: u32) {
        if color == self.background {
            return;
        }
        if let Some(last) = self.rectangles.last_mut()
            && last.color == color
            && last.bounds.origin.y == origin.y
            && (last.bounds.right() - origin.x).abs() < px(0.1)
        {
            last.bounds.size.width += self.metrics.width;
        } else {
            self.rectangle(origin, self.metrics.width, self.metrics.height, color);
        }
    }

    fn rectangle(&mut self, origin: Point<Pixels>, width: Pixels, height: Pixels, color: u32) {
        self.rectangles.push(Background {
            bounds: Bounds {
                origin,
                size: size(width, height),
            },
            color,
        });
    }

    fn text(
        &mut self,
        origin: Point<Pixels>,
        col: usize,
        decoration: Decoration,
        text: String,
        window: &Window,
    ) {
        let simple = text.len() == 1;
        if simple
            && let Some(run) = &mut self.pending
            && run.origin.y == origin.y
            && run.next_column == col
            && run.decoration == decoration
        {
            run.text.push_str(&text);
            run.next_column += 1;
            return;
        }
        self.flush(window);
        if simple {
            self.pending = Some(PendingRun {
                origin,
                decoration,
                text,
                next_column: col + 1,
            });
        } else {
            let line = decoration.shape(text, None, window);
            self.glyphs.push(GlyphRun { origin, line });
        }
    }

    pub(super) fn paint(self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        if self.background != BACKGROUND {
            window.paint_quad(fill(bounds, rgb(self.background)));
        }
        for rectangle in self.rectangles {
            let absolute = Bounds {
                origin: bounds.origin + rectangle.bounds.origin,
                size: rectangle.bounds.size,
            };
            window.paint_quad(fill(absolute, rgb(rectangle.color)));
        }
        for glyphs in self.glyphs {
            let _ = glyphs.line.paint(
                bounds.origin + glyphs.origin,
                self.metrics.height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
        if let Some(run) = self.composition {
            let origin = bounds.origin + run.origin;
            window.paint_quad(fill(
                Bounds::new(origin, size(run.line.width, self.metrics.height)),
                rgb(self.background),
            ));
            let _ = run.line.paint(
                origin,
                self.metrics.height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }
}

pub(super) fn prepare<T: EventListener>(
    terminal: &Term<T>,
    metrics: CellMetrics,
    focused: bool,
    cursor_visible: bool,
    composition: &str,
    window: &Window,
) -> Frame {
    let view = terminal.renderable_content();
    let background = packed(terminal_color(view.colors, NamedColor::Background as usize));
    let mut frame = Frame {
        metrics,
        background,
        rectangles: Vec::new(),
        glyphs: Vec::new(),
        pending: None,
        composition: None,
    };
    let cursor = view.cursor;
    let cursor_color = packed(terminal_color(view.colors, NamedColor::Cursor as usize));
    let show_cursor = cursor.shape != CursorShape::Hidden && (!focused || cursor_visible);
    for cell in view.display_iter {
        let row = cell.point.line.0 + view.display_offset as i32;
        let column = cell.point.column.0;
        let origin = point(metrics.width * column as f32, metrics.height * row as f32);
        let flags = cell.flags;
        let mut fg = color(view.colors, cell.fg, flags, true);
        let mut bg = color(view.colors, cell.bg, flags, false);
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if view
            .selection
            .is_some_and(|selection| selection.contains_cell(&cell, cursor.point, cursor.shape))
        {
            bg = 0x39705c;
            fg = 0xffffff;
        }
        let cursor_cell = show_cursor && cursor.point == cell.point;
        if cursor_cell && focused && cursor.shape == CursorShape::Block {
            fg = background;
            bg = cursor_color;
        }
        frame.background(origin, bg);
        if cursor_cell {
            if !focused || cursor.shape == CursorShape::HollowBlock {
                let edge = px(1.);
                frame.rectangle(origin, metrics.width, edge, cursor_color);
                frame.rectangle(origin, edge, metrics.height, cursor_color);
                frame.rectangle(
                    origin + point(px(0.), metrics.height - edge),
                    metrics.width,
                    edge,
                    cursor_color,
                );
                frame.rectangle(
                    origin + point(metrics.width - edge, px(0.)),
                    edge,
                    metrics.height,
                    cursor_color,
                );
            } else if cursor.shape == CursorShape::Beam {
                frame.rectangle(origin, px(2.), metrics.height, cursor_color);
            } else if cursor.shape == CursorShape::Underline {
                frame.rectangle(
                    origin + point(px(0.), metrics.height - px(2.)),
                    metrics.width,
                    px(2.),
                    cursor_color,
                );
            }
        }
        let underlined = flags.intersects(Flags::ALL_UNDERLINES) || cell.hyperlink().is_some();
        let strike = flags.contains(Flags::STRIKEOUT);
        let spacer = flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
        let blank = cell.c == ' ' || cell.c == '\t';
        if spacer || flags.contains(Flags::HIDDEN) || (blank && !underlined && !strike) {
            continue;
        }
        let mut text = if blank {
            " ".into()
        } else {
            String::from(cell.c)
        };
        if let Some(combining) = cell.zerowidth() {
            text.extend(combining.iter().copied());
        }
        let underline = underlined.then(|| {
            cell.underline_color()
                .map(|underline| color(view.colors, underline, Flags::empty(), true))
                .unwrap_or(fg)
        });
        frame.text(
            origin,
            column,
            Decoration {
                fg,
                underline,
                bold: flags.contains(Flags::BOLD),
                italic: flags.contains(Flags::ITALIC),
                wavy: flags.contains(Flags::UNDERCURL),
                double: flags.contains(Flags::DOUBLE_UNDERLINE),
                strike,
            },
            text,
            window,
        );
    }
    frame.flush(window);
    if focused && !composition.is_empty() {
        let origin = point(
            metrics.width * cursor.point.column.0 as f32,
            metrics.height * (cursor.point.line.0 + view.display_offset as i32) as f32,
        );
        let line = Decoration {
            fg: TEXT,
            underline: Some(ACCENT),
            bold: false,
            italic: false,
            wavy: false,
            double: false,
            strike: false,
        }
        .shape(composition.replace('\n', " "), None, window);
        frame.composition = Some(GlyphRun { origin, line });
    }
    frame
}

fn packed(color: Rgb) -> u32 {
    u32::from_be_bytes([0, color.r, color.g, color.b])
}

fn rgb_components(color: u32) -> Rgb {
    let [_, r, g, b] = color.to_be_bytes();
    Rgb { r, g, b }
}

fn dim(color: Rgb) -> Rgb {
    Rgb {
        r: (f32::from(color.r) * 0.66) as u8,
        g: (f32::from(color.g) * 0.66) as u8,
        b: (f32::from(color.b) * 0.66) as u8,
    }
}

pub(super) fn terminal_color(colors: &Colors, index: usize) -> Rgb {
    if index < 269
        && let Some(color) = colors[index]
    {
        return color;
    }
    match index {
        0..=15 => rgb_components(ANSI[index]),
        16..=231 => {
            let value = index - 16;
            let shades = [0, 95, 135, 175, 215, 255];
            Rgb {
                r: shades[value / 36],
                g: shades[value / 6 % 6],
                b: shades[value % 6],
            }
        }
        232..=255 => {
            let value = 8 + (index as u8 - 232) * 10;
            Rgb {
                r: value,
                g: value,
                b: value,
            }
        }
        257 => rgb_components(BACKGROUND),
        258 => rgb_components(ACCENT),
        259..=266 => dim(rgb_components(ANSI[index - 259])),
        268 => dim(rgb_components(TEXT)),
        _ => rgb_components(TEXT),
    }
}

fn color(colors: &Colors, color: Color, flags: Flags, foreground: bool) -> u32 {
    let color = match color {
        Color::Spec(color) => color,
        Color::Named(color) if foreground && flags.contains(Flags::BOLD) => {
            terminal_color(colors, color.to_bright() as usize)
        }
        Color::Named(color) => terminal_color(colors, color as usize),
        Color::Indexed(index) => terminal_color(colors, index as usize),
    };
    packed(if foreground && flags.contains(Flags::DIM) {
        dim(color)
    } else {
        color
    })
}
