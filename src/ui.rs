use gpui::{
    AnyElement, AppContext, AssetSource, Div, InteractiveElement, IntoElement, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Svg, Window, div, px, rgb, svg,
};
use include_dir::{Dir, include_dir};
use std::borrow::Cow;

pub const CANVAS: u32 = 0x17201f;
pub const RAIL: u32 = 0x111918;
pub const PANEL: u32 = 0x151e1d;
pub const CHROME: u32 = 0x121b19;
pub const CONTROL: u32 = 0x202b29;
pub const HOVER: u32 = 0x283633;
pub const SELECTED: u32 = 0x233832;
pub const LINE: u32 = 0x2b3a36;
pub const MUTED: u32 = 0x9baa9f;
pub const TEXT: u32 = 0xe0e8e4;
pub const ACCENT: u32 = 0xa4dec6;
pub const WARN: u32 = 0xe5bf89;
pub const ERROR: u32 = 0xf0ad9f;
pub const MONO: &str = "Menlo";

static ASSETS: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/assets/icons");

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ASSETS
            .get_file(path)
            .map(|file| Cow::Borrowed(file.contents())))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let directory = if path.is_empty() {
            Some(&ASSETS)
        } else {
            ASSETS.get_dir(path)
        };
        Ok(directory
            .into_iter()
            .flat_map(Dir::files)
            .map(|file| file.path().to_string_lossy().to_string().into())
            .collect())
    }
}

pub fn icon(name: &str, size: f32, color: u32) -> Svg {
    svg()
        .path(format!("{name}.svg"))
        .size(px(size))
        .text_color(rgb(color))
        .flex_none()
}

pub fn button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    body: impl IntoElement,
) -> Stateful<Div> {
    button_with_hover(id, label, body, HOVER)
}

pub fn button_with_hover(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    body: impl IntoElement,
    color: u32,
) -> Stateful<Div> {
    button_base(id, label, body).hover(move |style| style.bg(rgb(color)))
}

pub fn button_base(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    body: impl IntoElement,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .role(gpui::accesskit::Role::Button)
        .aria_label(label)
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .h(px(30.))
        .px(px(8.))
        .focus(|style| style.border_1().border_color(rgb(ACCENT)))
        .child(body)
}

pub fn icon_button(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    image: &'static str,
    color: u32,
) -> Stateful<Div> {
    button(id, label, icon(image, 16., color))
        .w(px(30.))
        .px_0()
        .tooltip(move |_window: &mut Window, cx| cx.new(|_| Tooltip(label.into())).into())
}

struct Tooltip(SharedString);

impl gpui::Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .bg(rgb(CHROME))
            .border_1()
            .border_color(rgb(LINE))
            .rounded(px(5.))
            .px(px(8.))
            .py(px(4.))
            .text_size(px(12.))
            .text_color(rgb(TEXT))
            .child(self.0.clone())
    }
}

pub fn labeled_icon(name: &str, label: impl Into<SharedString>, color: u32) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(7.))
        .min_w_0()
        .child(icon(name, 15., color))
        .child(div().truncate().child(label.into()))
        .into_any_element()
}
