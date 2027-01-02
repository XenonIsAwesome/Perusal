//! Small design kit: palette, fonts, buttons, badges, and the rendered text field.
use crate::icons::Icon;
use gpui::{
    canvas, div, prelude::*, px, rgb, Animation, AnimationExt, AnyView, App, ClipboardItem,
    Context, Div, FontWeight, Hsla, Keystroke, MouseButton, Pixels, Render, SharedString, Stateful,
    Window,
};
use perusal_app::labels;
use perusal_app::markdown::Change;
use perusal_app::textfield::{is_paste, TextField};
use perusal_app::theme::Theme;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

pub fn col(t: &BTreeMap<String, String>, k: &str) -> Hsla {
    let h = t
        .get(k)
        .map(|s| s.trim_start_matches('#'))
        .unwrap_or("ff00ff");
    rgb(u32::from_str_radix(h, 16).unwrap_or(0xff00ff)).into()
}

#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Hsla,
    pub surface: Hsla,
    pub border: Hsla,
    pub fg: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub hover: Hsla,
    pub success: Hsla,
    pub danger: Hsla,
    pub warn: Hsla,
    pub ai: Hsla,
    pub added: Hsla,
    pub removed: Hsla,
    pub added_word: Hsla,
    pub removed_word: Hsla,
    /// keyword, string, comment, number, type, function
    pub syn: [Hsla; 6],
}

impl Pal {
    pub fn new(t: &Theme) -> Self {
        Pal {
            bg: col(&t.ui, "background"),
            surface: col(&t.ui, "surface"),
            border: col(&t.ui, "border"),
            fg: col(&t.ui, "foreground"),
            muted: col(&t.ui, "muted"),
            accent: col(&t.ui, "accent"),
            hover: col(&t.ui, "hover"),
            success: col(&t.status, "ci_passed"),
            danger: col(&t.status, "ci_failed"),
            warn: col(&t.status, "ci_running"),
            ai: col(&t.status, "ai"),
            added: col(&t.diff, "added"),
            removed: col(&t.diff, "removed"),
            added_word: col(&t.diff, "added_word"),
            removed_word: col(&t.diff, "removed_word"),
            syn: ["keyword", "string", "comment", "number", "type", "function"]
                .map(|k| col(&t.syntax, k)),
        }
    }
    pub fn syntax(&self, c: perusal_diff::text::Class) -> Hsla {
        use perusal_diff::text::Class::*;
        self.syn[match c {
            Keyword | Other => 0,
            String => 1,
            Comment => 2,
            Number => 3,
            Type => 4,
            Function => 5,
        }]
    }
}

#[derive(Clone)]
pub struct Fonts {
    pub ui: SharedString,
    pub mono: SharedString,
}

/// Picks installed fonts: a pleasant UI font if present, else the platform UI font; a good monospace if present.
/// Families to use for bold and italic text. Normally the UI font itself; when the UI font has no such face installed
/// (the weight/style silently falls back to regular), another installed family that does is used so the difference is visible.
static VARIANTS: std::sync::OnceLock<(Option<SharedString>, Option<SharedString>)> =
    std::sync::OnceLock::new();
fn variant_families(cx: &App, ui: &str) -> (Option<SharedString>, Option<SharedString>) {
    let ts = cx.text_system();
    let names = ts.all_font_names();
    let has_face = |fam: &str, bold: bool| {
        let reg = gpui::font(fam.to_string());
        let mut v = reg.clone();
        if bold {
            v.weight = FontWeight::BOLD;
        } else {
            v.style = gpui::FontStyle::Italic;
        }
        ts.resolve_font(&v) != ts.resolve_font(&reg)
    };
    let alt = |bold: bool| -> Option<SharedString> {
        if has_face(ui, bold) {
            return None;
        }
        [
            "Noto Sans",
            "DejaVu Sans",
            "Liberation Sans",
            "Roboto",
            "Cantarell",
            "Arial",
            "Helvetica",
            "Segoe UI",
            "SF Pro Text",
            "Inter",
        ]
        .iter()
        .find(|f| names.iter().any(|n| n == *f) && has_face(f, bold))
        .map(|f| SharedString::from(f.to_string()))
    };
    (alt(true), alt(false))
}

/// Process-wide switch for decorative animation (set from settings).
pub static REDUCED_MOTION: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
pub fn reduced_motion() -> bool {
    REDUCED_MOTION.load(std::sync::atomic::Ordering::Relaxed)
}

/// Fonts with the user's chosen families (when installed) taking precedence over the built-in pick.
pub fn pick_fonts_for(cx: &App, s: &perusal_app::settings::Settings) -> Fonts {
    let mut f = pick_fonts(cx);
    let names = cx.text_system().all_font_names();
    if !s.ui_font.is_empty() && names.contains(&s.ui_font) {
        f.ui = s.ui_font.clone().into();
    }
    if !s.code_font.is_empty() && names.contains(&s.code_font) {
        f.mono = s.code_font.clone().into();
    }
    f
}

pub fn pick_fonts(cx: &App) -> Fonts {
    let names = cx.text_system().all_font_names();
    let has = |n: &str| names.iter().any(|x| x == n);
    let pick = |c: &[&str], fallback: &str| {
        c.iter()
            .find(|n| has(n))
            .map(|s| s.to_string())
            .unwrap_or_else(|| fallback.to_string())
    };
    let ui = pick(
        &[
            "Inter",
            "Segoe UI",
            "SF Pro Text",
            "Cantarell",
            "Noto Sans",
            "Roboto",
        ],
        ".SystemUIFont",
    );
    let _ = VARIANTS.set(variant_families(cx, &ui));
    Fonts {
        ui: pick(
            &[
                "Inter",
                "Segoe UI",
                "SF Pro Text",
                "Cantarell",
                "Noto Sans",
                "Roboto",
            ],
            ".SystemUIFont",
        )
        .into(),
        mono: pick(
            &[
                "JetBrains Mono",
                "Fira Code",
                "Cascadia Mono",
                "SF Mono",
                "Menlo",
                "DejaVu Sans Mono",
                "Liberation Mono",
                "Noto Sans Mono",
            ],
            "monospace",
        )
        .into(),
    }
}

const LOGO_PNG: &[u8] = include_bytes!("../assets/perusal-256.png");
/// The Perusal icon at `size` px.
pub fn logo(size: f32) -> gpui::Img {
    static IMG: std::sync::OnceLock<std::sync::Arc<gpui::Image>> = std::sync::OnceLock::new();
    let im = IMG
        .get_or_init(|| {
            std::sync::Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                LOGO_PNG.to_vec(),
            ))
        })
        .clone();
    gpui::img(gpui::ImageSource::Image(im))
        .size(px(size))
        .flex_none()
}
const EGG_JPG: &[u8] = include_bytes!("../assets/easter-egg.jpg");
/// The easter-egg picture (embedded, so showing it never touches the network), 465x430 scaled to `w` px wide.
pub fn easter_egg(w: f32) -> gpui::Img {
    static IMG: std::sync::OnceLock<std::sync::Arc<gpui::Image>> = std::sync::OnceLock::new();
    let im = IMG
        .get_or_init(|| {
            std::sync::Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Jpeg,
                EGG_JPG.to_vec(),
            ))
        })
        .clone();
    gpui::img(gpui::ImageSource::Image(im))
        .w(px(w))
        .h(px(w * 430.0 / 465.0))
        .flex_none()
        .rounded_md()
}
/// The icon as the window icon (X11 only; Wayland takes it from the desktop entry).
pub fn window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    image::load_from_memory_with_format(LOGO_PNG, image::ImageFormat::Png)
        .ok()
        .map(|i| std::sync::Arc::new(i.to_rgba8()))
}

pub fn badge(text: impl Into<SharedString>, fg: Hsla, bg: Hsla) -> Div {
    div()
        .px_2()
        .rounded_full()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .bg(bg)
        .child(text.into())
}
pub fn kbd(text: impl Into<SharedString>, p: &Pal) -> Div {
    div()
        .px(px(5.0))
        .rounded_sm()
        .border_1()
        .border_color(p.border)
        .bg(p.surface)
        .text_xs()
        .text_color(p.fg)
        .child(text.into())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Btn {
    Primary,
    Secondary,
    Ghost,
}

/// Feeds a key to a field, doing clipboard I/O. Returns true if the key was used.
pub fn field_key(f: &mut TextField, ks: &Keystroke, cx: &mut App) -> bool {
    let m = &ks.modifiers;
    let ctrl = m.control || m.platform;
    let clip = if is_paste(&ks.key, ctrl, m.shift) {
        cx.read_from_clipboard().and_then(|c| c.text())
    } else {
        None
    };
    let o = f.apply(
        &ks.key,
        ctrl,
        m.shift,
        m.alt,
        ks.key_char.as_deref(),
        clip.as_deref(),
    );
    if let Some(t) = o.copy {
        cx.write_to_clipboard(ClipboardItem::new_string(t));
    }
    o.consumed
}

/// Bounds of a rendered text field, recorded each paint so mouse positions can be mapped to characters.
pub type FieldBounds = Rc<Cell<gpui::Bounds<Pixels>>>;
pub fn new_bounds() -> FieldBounds {
    Rc::new(Cell::new(gpui::Bounds::default()))
}

/// Char index in `text` at window x position `x` (the text starts at the left edge of `bounds`).
pub fn hit_char(
    window: &Window,
    text: &str,
    family: &SharedString,
    size: Pixels,
    bounds: &gpui::Bounds<Pixels>,
    x: Pixels,
) -> usize {
    if text.is_empty() || x <= bounds.origin.x {
        return 0;
    }
    let run = gpui::TextRun {
        len: text.len(),
        font: gpui::font(family.clone()),
        color: gpui::white(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text.to_string().into(), size, &[run], None);
    let byte = line
        .index_for_x(x - bounds.origin.x)
        .unwrap_or(text.len())
        .min(text.len());
    let mut b = byte;
    while b > 0 && !text.is_char_boundary(b) {
        b -= 1;
    }
    text[..b].chars().count()
}

/// Mouse down in a field: caret placement, Shift extends, double-click selects a word, triple-click everything.
fn scrolled(
    f: &TextField,
    window: &Window,
    bounds: &gpui::Bounds<Pixels>,
    family: &SharedString,
    size: Pixels,
) -> gpui::Bounds<Pixels> {
    let start = f.selection().map(|s| s.0).unwrap_or(f.cursor);
    let x0 = line_scroll(
        window,
        &f.text,
        start,
        family,
        size,
        bounds.size.width.into(),
    );
    let mut b = *bounds;
    b.origin.x -= px(x0);
    b
}
pub fn field_mouse_down(
    f: &mut TextField,
    window: &Window,
    bounds: &gpui::Bounds<Pixels>,
    family: &SharedString,
    size: Pixels,
    ev: &gpui::MouseDownEvent,
) {
    let bounds = &scrolled(f, window, bounds, family, size);
    let i = hit_char(window, &f.text, family, size, bounds, ev.position.x);
    match ev.click_count {
        2 => f.select_word(i),
        3.. => f.select_all(),
        _ => f.set_cursor(i, ev.modifiers.shift),
    }
}
/// Mouse drag in a field: extends the selection from where it started.
pub fn field_mouse_drag(
    f: &mut TextField,
    window: &Window,
    bounds: &gpui::Bounds<Pixels>,
    family: &SharedString,
    size: Pixels,
    x: Pixels,
) {
    let bounds = &scrolled(f, window, bounds, family, size);
    let i = hit_char(window, &f.text, family, size, bounds, x);
    if f.anchor.is_none() {
        f.anchor = Some(f.cursor);
    }
    f.cursor = i;
}

// ---- icons, tooltips, loading indicator
pub fn icon(i: Icon, size: f32, color: Hsla) -> Div {
    div()
        .font_family("Material Icons")
        .text_size(px(size))
        .line_height(px(size))
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .text_color(color)
        .child(i.0.to_string())
}

/// A small circular spinner: a ring of dots that fade in turn, so it reads as spinning.
pub fn spinner(p: &Pal, size: f32) -> Div {
    let (c, n) = (p.accent, 8usize);
    let r = size / 2.0 - 2.0;
    div().relative().size(px(size)).flex_none().children(
        (0..n)
            .map(|i| {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                div()
                    .absolute()
                    .left(px(size / 2.0 + r * a.sin() - 1.5))
                    .top(px(size / 2.0 - r * a.cos() - 1.5))
                    .size(px(3.0))
                    .rounded_full()
                    .bg(c)
                    .with_animation(
                        ("spin", i),
                        Animation::new(Duration::from_millis(900)).repeat(),
                        move |d, t| {
                            d.opacity(1.0 - 0.85 * (t - i as f32 / n as f32).rem_euclid(1.0))
                        },
                    )
            })
            .collect::<Vec<_>>(),
    )
}
/// A thin indeterminate progress bar along the bottom edge of its (relatively positioned) parent.
pub fn indeterminate_bar(p: &Pal) -> Div {
    div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .h(px(2.0))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top_0()
                .h_full()
                .w(gpui::relative(0.3))
                .bg(p.accent)
                .with_animation(
                    "indet",
                    Animation::new(Duration::from_millis(1400)).repeat(),
                    |d, t| d.left(gpui::relative(t * 1.3 - 0.3)),
                ),
        )
}

/// Small copy button for error messages: puts the whole message on the clipboard.
pub fn copy_btn(id: impl Into<gpui::ElementId>, text: String, p: &Pal) -> Stateful<Div> {
    lbtn(
        id,
        crate::icons::CONTENT_COPY,
        "Copy this message",
        "Copy",
        2,
        Btn::Ghost,
        Lv::full(),
        p,
    )
    .on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        cx.stop_propagation();
    })
}

/// Round user picture. Draws the downloaded image when the host gave one and it is on disk; otherwise (or if it fails to decode) the
/// placeholder: two letters of the name on a colour hashed from it. `name` is the login (or git author name for local committers).
pub fn avatar(name: &str, size: f32) -> gpui::AnyElement {
    let url = crate::avatars::url_for(name);
    avatar_with(name, url.as_deref(), size)
}
pub fn avatar_with(name: &str, url: Option<&str>, size: f32) -> gpui::AnyElement {
    let sw = perusal_app::avatar::swatch(name);
    let letters = perusal_app::avatar::initials(name);
    let c = |v: [u8; 3]| -> Hsla {
        rgb(((v[0] as u32) << 16) | ((v[1] as u32) << 8) | v[2] as u32).into()
    };
    let (bg, fg) = (c(sw.bg), c(sw.fg));
    let place = std::rc::Rc::new(move || {
        div()
            .size(px(size))
            .flex_none()
            .rounded_full()
            .bg(bg)
            .text_color(fg)
            .flex()
            .items_center()
            .justify_center()
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(size * 0.42))
            .line_height(px(size))
            .child(letters.clone())
    });
    if let Some(u) = url {
        if let Some(path) = crate::avatars::cached(u) {
            return div()
                .size(px(size))
                .flex_none()
                .rounded_full()
                .overflow_hidden()
                .child(
                    gpui::img(path)
                        .size(px(size))
                        .rounded_full()
                        .object_fit(gpui::ObjectFit::Cover)
                        .with_loading({
                            let p = place.clone();
                            move || p().into_any_element()
                        })
                        .with_fallback(move || place().into_any_element()),
                )
                .into_any_element();
        }
        crate::avatars::request(u);
    }
    place().into_any_element()
}

pub struct TipView {
    text: SharedString,
    p: Pal,
}
impl Render for TipView {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py(px(4.0))
            .rounded_md()
            .bg(self.p.fg)
            .text_color(self.p.bg)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .child(self.text.clone())
    }
}
pub fn tip(el: Stateful<Div>, text: impl Into<SharedString>, p: &Pal) -> Stateful<Div> {
    let (text, p) = (text.into(), *p);
    el.tooltip(move |_w, cx| -> AnyView {
        cx.new(|_| TipView {
            text: text.clone(),
            p,
        })
        .into()
    })
}

/// Text, background, hover and border colour of a button kind.
fn btn_colors(kind: Btn, p: &Pal) -> (Hsla, Hsla, Hsla, Hsla) {
    match kind {
        Btn::Primary => (
            gpui::white(),
            {
                let mut g = p.success;
                if g.l > 0.4 {
                    g.l *= 0.62;
                }
                g
            },
            p.success,
            gpui::transparent_black(),
        ),
        Btn::Secondary => (p.fg, p.surface, p.hover, p.border),
        Btn::Ghost => (
            p.muted,
            gpui::transparent_black(),
            p.hover,
            gpui::transparent_black(),
        ),
    }
}

/// A compact icon-only button with a tooltip. Attach `.on_click(...)` to the result.
pub fn icon_btn(
    id: impl Into<gpui::ElementId>,
    i: Icon,
    tooltip: &str,
    kind: Btn,
    p: &Pal,
) -> Stateful<Div> {
    let (fg, bg, hv, border) = btn_colors(kind, p);
    let b = div()
        .id(id)
        .size(px(30.0))
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .rounded_md()
        .border_1()
        .border_color(border)
        .bg(bg)
        .cursor_pointer()
        .hover(move |s| s.bg(hv))
        .child(icon(i, 18.0, fg));
    tip(b, tooltip.to_string(), p)
}

/// Icon plus text button.
pub fn icon_text_btn(
    id: impl Into<gpui::ElementId>,
    i: Icon,
    label: impl Into<SharedString>,
    kind: Btn,
    p: &Pal,
) -> Stateful<Div> {
    let (fg, bg, hv, border) = btn_colors(kind, p);
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .h(px(30.0))
        .flex_none()
        .rounded_md()
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(move |s| s.bg(hv))
        .child(icon(i, 17.0, fg))
        .child(label.into())
}

/// Three pulsing dots: an agent is working.
pub fn loading_dots(p: &Pal) -> Div {
    let c = p.accent;
    if reduced_motion() {
        return div().flex().items_center().gap(px(4.0)).children(
            (0..3usize)
                .map(|_| div().size(px(7.0)).rounded_full().bg(c).opacity(0.7))
                .collect::<Vec<_>>(),
        );
    }
    div().flex().items_center().gap(px(4.0)).children(
        (0..3usize)
            .map(|i| {
                div().size(px(7.0)).rounded_full().bg(c).with_animation(
                    ("dot", i),
                    Animation::new(Duration::from_millis(1200)).repeat(),
                    move |d, t| {
                        let phase =
                            ((t * std::f32::consts::TAU) - i as f32 * 0.9).sin() * 0.5 + 0.5;
                        d.opacity(0.2 + 0.8 * phase)
                    },
                )
            })
            .collect::<Vec<_>>(),
    )
}

/// Records the bounds of the element it is placed in (absolute, fills the parent).
pub fn bounds_probe(b: &FieldBounds) -> impl IntoElement {
    let b = b.clone();
    canvas(move |bounds, _, _| b.set(bounds), |_, _, _, _| {})
        .absolute()
        .size_full()
}

/// Renders a text field's text with selection and caret.
pub fn field_text(f: &TextField, focused: bool, placeholder: &str, p: &Pal) -> Div {
    let (before, sel, after) = f.parts();
    if f.is_empty() {
        let caret = || div().w(px(1.5)).h(px(15.0)).bg(p.accent).flex_none();
        return div()
            .flex()
            .items_center()
            .when(focused, |d| d.child(caret()))
            .child(div().text_color(p.muted).child(placeholder.to_string()));
    }
    scrolling_line(before, sel, after, focused, p)
}

/// One line of text with its caret or selection. When the line is wider than the field, the end of the text before the caret stays
/// visible (the line scrolls as you type): the part before the caret shrinks from its left edge, the rest keeps its size.
fn scrolling_line(before: String, sel: String, after: String, focused: bool, p: &Pal) -> Div {
    let caret = || div().w(px(1.5)).h(px(15.0)).bg(p.accent).flex_none();
    div()
        .flex()
        .items_center()
        .whitespace_nowrap()
        .overflow_hidden()
        .w_full()
        .child(
            div()
                .flex()
                .flex_shrink(1.0)
                .min_w_0()
                .overflow_hidden()
                .justify_end()
                .child(div().flex_none().child(before)),
        )
        .when(!sel.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .bg(p.accent.opacity(0.35))
                    .child(sel.clone()),
            )
        })
        .when(focused && sel.is_empty(), |d| d.child(caret()))
        .child(div().flex_none().child(after))
}

fn text_w(window: &Window, s: &str, family: &SharedString, size: Pixels) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    let run = gpui::TextRun {
        len: s.len(),
        font: gpui::font(family.clone()),
        color: gpui::white(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(s.to_string().into(), size, &[run], None)
        .width
        .into()
}
/// How far a single line of text is scrolled left inside its field (matches [`scrolling_line`]).
fn line_scroll(
    window: &Window,
    line: &str,
    caret_or_sel_start: usize,
    family: &SharedString,
    size: Pixels,
    avail: f32,
) -> f32 {
    let w = text_w(window, line, family, size);
    if w <= avail {
        return 0.0;
    }
    let before: String = line.chars().take(caret_or_sel_start).collect();
    text_w(window, &before, family, size)
        .min(w - avail)
        .max(0.0)
}

/// On/off switch visual (wrap in an element with an on_click).
pub fn switch(on: bool, p: &Pal) -> Div {
    div()
        .w(px(34.0))
        .h(px(18.0))
        .rounded_full()
        .p(px(2.0))
        .flex()
        .when(on, |d| d.justify_end())
        .bg(if on { p.success } else { p.border })
        .flex_none()
        .child(div().size(px(14.0)).rounded_full().bg(gpui::white()))
}

/// Segmented control cell.
pub fn seg_cell(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    p: &Pal,
) -> Stateful<Div> {
    let (fg, hv) = (p.fg, p.hover);
    div()
        .id(id)
        .px_3()
        .py(px(3.0))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .text_color(if on { p.fg } else { p.muted })
        .bg(if on {
            p.hover
        } else {
            gpui::transparent_black()
        })
        .hover(move |s| s.text_color(fg).bg(hv))
        .child(label.into())
}
pub fn seg_box(p: &Pal) -> Div {
    div()
        .flex()
        .rounded_md()
        .border_1()
        .border_color(p.border)
        .overflow_hidden()
}

/// Renders parsed markdown as a document.
/// Highlight runs per line of `text` (parsed as a whole file, so multi-line comments and strings work): byte ranges within each line.
pub fn line_spans(
    lang: &str,
    text: &str,
    p: &Pal,
) -> Vec<Vec<(std::ops::Range<usize>, gpui::HighlightStyle)>> {
    perusal_app::markdown::line_classes(lang, text)
        .into_iter()
        .map(|v| {
            v.into_iter()
                .map(|(r, c)| {
                    (
                        r,
                        gpui::HighlightStyle {
                            color: Some(p.syntax(c)),
                            ..Default::default()
                        },
                    )
                })
                .collect()
        })
        .collect()
}

pub use perusal_app::markdown::fence_language;

fn code_lines(text: &str, lang: &str, p: &Pal) -> Vec<Div> {
    let spans = line_spans(lang, text, p);
    text.split('\n')
        .enumerate()
        .map(|(i, l)| {
            let mut runs = spans.get(i).cloned().unwrap_or_default();
            if find_active() {
                let extra = find_runs(l);
                if !extra.is_empty() {
                    runs = gpui::combine_highlights(runs, extra).collect();
                }
            }
            div().whitespace_nowrap().child(
                gpui::StyledText::new(if l.is_empty() {
                    " ".to_string()
                } else {
                    l.to_string()
                })
                .with_highlights(runs),
            )
        })
        .collect()
}

thread_local! { static MD_ZOOM: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) }; }
/// Zoom factor applied to absolute sizes (headings, code, line height) in the Markdown renderer; set around a draw, reset to 1.0 after.
pub fn set_md_zoom(z: f32) {
    MD_ZOOM.with(|c| c.set(z));
}
fn z(v: f32) -> f32 {
    v * MD_ZOOM.with(|c| c.get())
}

/// Renders Markdown blocks. `original` is the code a ```suggestion block would replace (shown as a diff, like GitLab).
pub fn markdown_view_ctx(
    blocks: &[perusal_app::markdown::Block],
    p: &Pal,
    mono: &SharedString,
    original: Option<&str>,
) -> Div {
    use perusal_app::markdown::Block;
    let mut col = div().flex().flex_col().gap_3();
    for b in blocks {
        col = col.child(match b {
            Block::Heading(l, spans) => {
                let size = z(match l {
                    1 => 28.0,
                    2 => 22.0,
                    3 => 18.0,
                    4 => 16.0,
                    _ => 14.0,
                });
                div()
                    .pt_2()
                    .pb_1()
                    .when(*l <= 2, |d| d.border_b_1().border_color(p.border))
                    .text_size(px(size))
                    .font_weight(FontWeight::BOLD)
                    .child(inline(spans, p, mono))
            }
            Block::Para(spans) => div()
                .text_color(p.fg)
                .line_height(px(z(22.0)))
                .child(inline(spans, p, mono)),
            Block::Code { lang, text } if lang.trim().starts_with("suggestion") => {
                let mut body = div()
                    .flex()
                    .flex_col()
                    .py_1()
                    .font_family(mono.clone())
                    .text_size(px(z(13.0)));
                match original {
                    Some(o) => {
                        for l in perusal_diff::text::suggestion_lines(o, text) {
                            use perusal_diff::text::Kind;
                            let (bg, word, sign, color) = match l.kind {
                                Kind::Added => (p.added, p.added_word, "+", p.success),
                                Kind::Removed => (p.removed, p.removed_word, "-", p.danger),
                                Kind::Context => (
                                    gpui::transparent_black(),
                                    gpui::transparent_black(),
                                    " ",
                                    p.muted,
                                ),
                            };
                            let runs: Vec<_> = l
                                .words
                                .iter()
                                .filter(|w| {
                                    w.0 < w.1
                                        && w.1 <= l.text.len()
                                        && l.text.is_char_boundary(w.0)
                                        && l.text.is_char_boundary(w.1)
                                })
                                .map(|w| {
                                    (
                                        w.0..w.1,
                                        gpui::HighlightStyle {
                                            background_color: Some(word),
                                            ..Default::default()
                                        },
                                    )
                                })
                                .collect();
                            body = body.child(
                                div()
                                    .flex()
                                    .bg(bg)
                                    .child(
                                        div()
                                            .w(px(22.0))
                                            .flex_none()
                                            .text_center()
                                            .text_color(color)
                                            .child(sign),
                                    )
                                    .child(
                                        div().flex_1().min_w_0().whitespace_nowrap().child(
                                            gpui::StyledText::new(if l.text.is_empty() {
                                                " ".to_string()
                                            } else {
                                                l.text.clone()
                                            })
                                            .with_highlights(runs),
                                        ),
                                    ),
                            );
                        }
                    }
                    None => {
                        for l in text.lines() {
                            body = body.child(
                                div()
                                    .flex()
                                    .bg(p.added)
                                    .child(
                                        div()
                                            .w(px(22.0))
                                            .flex_none()
                                            .text_center()
                                            .text_color(p.success)
                                            .child("+"),
                                    )
                                    .child(div().whitespace_nowrap().child(if l.is_empty() {
                                        " ".to_string()
                                    } else {
                                        l.to_string()
                                    })),
                            );
                        }
                    }
                }
                div()
                    .flex()
                    .flex_col()
                    .rounded_md()
                    .border_1()
                    .border_color(p.border)
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py(px(4.0))
                            .bg(p.surface)
                            .border_b_1()
                            .border_color(p.border)
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.muted)
                            .child(icon(crate::icons::LIGHTBULB, 15.0, p.warn))
                            .child("Suggested change"),
                    )
                    .child(body)
            }
            Block::Code { lang, text } => div()
                .flex()
                .flex_col()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(p.border)
                .bg(p.surface)
                .font_family(mono.clone())
                .text_size(px(z(13.0)))
                .overflow_hidden()
                .children(code_lines(text, fence_language(lang), p)),
            Block::List {
                ordered,
                start,
                items,
            } => div().flex().flex_col().gap_1().pl_4().children(
                items
                    .iter()
                    .enumerate()
                    .map(|(i, it)| {
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(22.0))
                                    .flex_none()
                                    .text_color(p.muted)
                                    .text_right()
                                    .child(if *ordered {
                                        format!("{}.", start + i as u64)
                                    } else {
                                        "•".to_string()
                                    }),
                            )
                            .child(
                                markdown_view_ctx(it, p, mono, original)
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1(),
                            )
                    })
                    .collect::<Vec<_>>(),
            ),
            Block::Quote(inner) => div()
                .pl_3()
                .border_l_4()
                .border_color(p.border)
                .text_color(p.muted)
                .child(markdown_view_ctx(inner, p, mono, original)),
            Block::Rule => div().h(px(1.0)).w_full().bg(p.border).my_2(),
            // a table is drawn as one piece per row when each row is commented on by itself: the pieces stack into one bordered table
            Block::Table { head, rows } => {
                let cell = |c: &Vec<perusal_app::markdown::Span>| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_3()
                        .py_1()
                        .border_r_1()
                        .border_color(p.border)
                        .child(inline(c, p, mono))
                };
                let mut t = div()
                    .flex()
                    .flex_col()
                    .border_l_1()
                    .border_r_1()
                    .border_b_1()
                    .border_color(p.border);
                if !head.is_empty() {
                    t = t.border_t_1().rounded_t_md().child(
                        div()
                            .flex()
                            .bg(p.surface)
                            .font_weight(FontWeight::SEMIBOLD)
                            .children(head.iter().map(&cell).collect::<Vec<_>>()),
                    );
                }
                t.children(
                    rows.iter()
                        .map(|r| {
                            div()
                                .flex()
                                .border_t_1()
                                .border_color(p.border)
                                .children(r.iter().map(&cell).collect::<Vec<_>>())
                        })
                        .collect::<Vec<_>>(),
                )
            }
            Block::CodeLine {
                text,
                runs,
                first,
                last,
                change,
            } => {
                let mut hl: Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> = runs
                    .iter()
                    .map(|(r, c)| {
                        (
                            r.clone(),
                            gpui::HighlightStyle {
                                color: Some(p.syntax(*c)),
                                ..Default::default()
                            },
                        )
                    })
                    .collect();
                if find_active() {
                    let extra = find_runs(text);
                    if !extra.is_empty() {
                        hl = gpui::combine_highlights(hl, extra).collect();
                    }
                }
                if *change == Change::Removed {
                    hl = gpui::combine_highlights(
                        hl,
                        [(
                            0..text.len(),
                            gpui::HighlightStyle {
                                strikethrough: Some(gpui::StrikethroughStyle {
                                    thickness: px(1.0),
                                    color: None,
                                }),
                                ..Default::default()
                            },
                        )],
                    )
                    .collect();
                }
                div()
                    .px_3()
                    .bg(match change {
                        Change::Added => p.added,
                        Change::Removed => p.removed,
                        _ => p.surface,
                    })
                    .border_l_1()
                    .border_r_1()
                    .border_color(p.border)
                    .font_family(mono.clone())
                    .text_size(px(z(13.0)))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .when(*first, |d| d.border_t_1().rounded_t_md().pt_2())
                    .when(*last, |d| d.border_b_1().rounded_b_md().pb_2())
                    .child(
                        gpui::StyledText::new(if text.is_empty() {
                            " ".to_string()
                        } else {
                            text.clone()
                        })
                        .with_highlights(hl),
                    )
            }
        });
    }
    col
}
pub fn markdown_view(blocks: &[perusal_app::markdown::Block], p: &Pal, mono: &SharedString) -> Div {
    markdown_view_ctx(blocks, p, mono, None)
}

// ---- Ctrl+F highlighting inside rendered Markdown
struct FindCtx {
    query: String,
    current: Option<usize>,
    seen: usize,
    hit: Hsla,
    cur: Hsla,
    fg: Hsla,
}
thread_local! { static FIND: std::cell::RefCell<Option<FindCtx>> = const { std::cell::RefCell::new(None) }; }

/// Like `markdown_view` but highlights every occurrence of `query` in the drawn text (`current` is the ordinal of the strongly highlighted one).
/// Occurrences are counted per text run in drawing order, matching `perusal_app::markdown::block_texts`.
pub fn markdown_view_find(
    blocks: &[perusal_app::markdown::Block],
    p: &Pal,
    mono: &SharedString,
    query: &str,
    current: Option<usize>,
) -> Div {
    if query.is_empty() {
        return markdown_view(blocks, p, mono);
    }
    FIND.with(|f| {
        *f.borrow_mut() = Some(FindCtx {
            query: query.to_string(),
            current,
            seen: 0,
            hit: p.warn.opacity(0.5),
            cur: p.accent.opacity(0.8),
            fg: p.fg,
        })
    });
    let el = markdown_view(blocks, p, mono);
    FIND.with(|f| *f.borrow_mut() = None);
    el
}
/// Highlight ranges for one text run (counts its occurrences toward the ordinal); empty when no search is active.
fn find_runs(text: &str) -> Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> {
    FIND.with(|f| {
        let mut f = f.borrow_mut();
        let Some(c) = f.as_mut() else { return vec![] };
        let hits = perusal_app::find::find_all(text, &c.query);
        let out = hits
            .iter()
            .enumerate()
            .map(|(k, r)| {
                (
                    r.clone(),
                    gpui::HighlightStyle {
                        background_color: Some(if c.current == Some(c.seen + k) {
                            c.cur
                        } else {
                            c.hit
                        }),
                        color: Some(c.fg),
                        ..Default::default()
                    },
                )
            })
            .collect();
        c.seen += hits.len();
        out
    })
}
fn find_active() -> bool {
    FIND.with(|f| f.borrow().is_some())
}
/// Clips run-level highlights to the piece `[start, start+len)` of the run and shifts them to piece coordinates.
fn clip_runs(
    runs: &[(std::ops::Range<usize>, gpui::HighlightStyle)],
    start: usize,
    len: usize,
) -> Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> {
    runs.iter()
        .filter_map(|(r, s)| {
            let (a, b) = (r.start.max(start), r.end.min(start + len));
            (a < b).then(|| (a - start..b - start, *s))
        })
        .collect()
}

/// Background of added or removed text in a rich diff.
fn change_bg(c: Change, p: &Pal) -> Option<Hsla> {
    match c {
        Change::Added => Some(p.added_word),
        Change::Removed => Some(p.removed_word),
        _ => None,
    }
}

/// Inline Markdown as a wrapping row of words, so each span can have its own weight, style, font and click action
/// (bold, italic, monospace code, clickable links).
fn inline(spans: &[perusal_app::markdown::Span], p: &Pal, mono: &SharedString) -> Div {
    let mut row = div().flex().flex_wrap().items_baseline();
    let mut n = 0usize;
    let hl = if find_active() {
        find_runs(&spans.iter().map(|s| s.text.as_str()).collect::<String>())
    } else {
        vec![]
    };
    let mut pos = 0usize; // byte offset of the current span in the joined text
    for s in spans {
        let span_start = pos;
        pos += s.text.len();
        if s.code {
            n += 1;
            let url = s.link.clone();
            let el = div()
                .id(("md-code", n))
                .px(px(5.0))
                .mx(px(1.0))
                .rounded(px(4.0))
                .bg(change_bg(s.change, p).unwrap_or(p.hover))
                .font_family(mono.clone())
                .text_size(px(z(13.0)))
                .text_color(if url.is_some() { p.accent } else { p.fg })
                .whitespace_nowrap()
                .child(match clip_runs(&hl, span_start, s.text.len()) {
                    r if r.is_empty() => div().child(s.text.clone()),
                    r => div().child(gpui::StyledText::new(s.text.clone()).with_highlights(r)),
                });
            row = row.child(match url {
                Some(u) => el
                    .cursor_pointer()
                    .on_click(move |_, _, cx| cx.open_url(&u))
                    .into_any_element(),
                None => el.into_any_element(),
            });
            continue;
        }
        let mut tok_pos = span_start;
        for tok in s.text.split_inclusive([' ', '\n']) {
            let tok_start = tok_pos;
            tok_pos += tok.len();
            if tok == "\n" {
                row = row.child(div().w_full().h(px(0.0)));
                continue;
            }
            n += 1;
            let t = tok.trim_end_matches('\n').to_string();
            let t_runs = clip_runs(&hl, tok_start, t.len());
            let mut el = div().id(("md-t", n)).whitespace_nowrap();
            let (bold_alt, italic_alt) = VARIANTS.get().cloned().unwrap_or((None, None));
            if s.bold {
                el = el.font_weight(FontWeight::BOLD);
            }
            if s.italic {
                el = el.italic();
            }
            // no real bold/italic face in the UI font: borrow one from another family, else tint so the emphasis is still visible
            if s.bold {
                if let Some(f) = &bold_alt {
                    el = el.font_family(f.clone());
                }
            }
            if s.italic {
                if let Some(f) = &italic_alt {
                    el = el.font_family(f.clone());
                }
            }
            if s.strike || s.change == Change::Removed {
                el = el.line_through();
            }
            if let Some(bg) = change_bg(s.change, p) {
                el = el.bg(bg).rounded(px(2.0));
            }
            let el = match &s.link {
                Some(u) => {
                    let u = u.clone();
                    el.text_color(p.accent)
                        .underline()
                        .cursor_pointer()
                        .on_click(move |_, _, cx| cx.open_url(&u))
                }
                None => el,
            };
            row = row.child(if t_runs.is_empty() {
                el.child(t)
            } else {
                el.child(gpui::StyledText::new(t).with_highlights(t_runs))
            });
            if tok.ends_with('\n') {
                row = row.child(div().w_full().h(px(0.0)));
            }
        }
    }
    row
}

// ---- multi-line field
pub const LINE_H: f32 = 20.0;

/// Renders a multi-line field: one row per line, with selection and caret.
pub fn field_multi(
    f: &TextField,
    focused: bool,
    placeholder: &str,
    p: &Pal,
    min_lines: usize,
) -> Div {
    let lh = px(LINE_H);
    if f.is_empty() {
        return div()
            .flex()
            .flex_col()
            .min_h(px(LINE_H * min_lines as f32))
            .child(
                div()
                    .h(lh)
                    .flex()
                    .items_center()
                    .when(focused, |d| {
                        d.child(div().w(px(1.5)).h(px(15.0)).bg(p.accent).flex_none())
                    })
                    .child(div().text_color(p.muted).child(placeholder.to_string())),
            );
    }
    let sel = f.selection();
    let mut start = 0usize;
    let mut rows = Vec::new();
    for l in f.text.split('\n') {
        let n = l.chars().count();
        let end = start + n;
        let cut = |a: usize, b: usize| -> String {
            l.chars().skip(a).take(b.saturating_sub(a)).collect()
        };
        let (s0, s1) = match sel {
            Some((a, b)) if b > start && a < end + 1 => (a.max(start) - start, b.min(end) - start),
            _ => (0, 0),
        };
        let caret_here = focused && sel.is_none() && f.cursor >= start && f.cursor <= end;
        let caret_at = f.cursor.saturating_sub(start).min(n);
        let row = if s1 > s0 {
            scrolling_line(cut(0, s0), cut(s0, s1), cut(s1, n), false, p).h(lh)
        } else if caret_here {
            scrolling_line(cut(0, caret_at), String::new(), cut(caret_at, n), true, p).h(lh)
        } else {
            div()
                .flex()
                .items_center()
                .h(lh)
                .whitespace_nowrap()
                .child(if l.is_empty() {
                    " ".to_string()
                } else {
                    l.to_string()
                })
        };
        rows.push(row);
        start = end + 1;
    }
    div()
        .flex()
        .flex_col()
        .min_h(px(LINE_H * min_lines as f32))
        .children(rows)
}

/// Char index in a multi-line field at a window position.
pub fn hit_multi(
    window: &Window,
    f: &TextField,
    family: &SharedString,
    size: Pixels,
    bounds: &gpui::Bounds<Pixels>,
    pos: gpui::Point<Pixels>,
) -> usize {
    let lines = f.lines();
    let rel: f32 = (pos.y - bounds.origin.y).into();
    let li = ((rel / LINE_H).floor().max(0.0) as usize).min(lines.len().saturating_sub(1));
    let (cl, cc) = f.line_col(f.selection().map(|s| s.0).unwrap_or(f.cursor));
    let x0 = if cl == li {
        line_scroll(
            window,
            lines[li],
            cc,
            family,
            size,
            bounds.size.width.into(),
        )
    } else {
        0.0
    };
    let mut sb = *bounds;
    sb.origin.x -= px(x0);
    let col = hit_char(window, lines[li], family, size, &sb, pos.x);
    f.index_of(li, col)
}

// ---- small visuals
/// Five small squares showing the ratio of added (green) to removed (red) lines, like GitHub and GitLab.
pub fn diff_squares(adds: u32, dels: u32, p: &Pal, size: f32) -> Div {
    let total = (adds + dels).max(1) as f32;
    let green = ((adds as f32 / total) * 5.0).round() as usize;
    div().flex().gap(px(2.0)).flex_none().children(
        (0..5usize)
            .map(|i| {
                div().size(px(size)).rounded_sm().bg(if adds + dels == 0 {
                    p.border
                } else if i < green {
                    p.success
                } else {
                    p.danger
                })
            })
            .collect::<Vec<_>>(),
    )
}

/// Dropdown trigger: current value with a chevron. Attach `.on_click(...)`.
pub fn dd_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    open: bool,
    p: &Pal,
) -> Stateful<Div> {
    let hv = p.hover;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .min_w(px(180.0))
        .px_3()
        .h(px(32.0))
        .rounded_md()
        .border_1()
        .border_color(if open { p.accent } else { p.border })
        .bg(p.bg)
        .cursor_pointer()
        .hover(move |s| s.bg(hv))
        .text_sm()
        .child(label.into())
        .child(icon(
            if open {
                crate::icons::EXPAND_LESS
            } else {
                crate::icons::EXPAND_MORE
            },
            18.0,
            p.muted,
        ))
}

/// CI status badge for the header. `state` is one of running, pending, passed, failed, canceled; `None` hides it.
pub fn ci_badge(state: &str, p: &Pal) -> Option<Stateful<Div>> {
    let (i, color, label, pulse) = match state {
        "running" => (crate::icons::SYNC, p.warn, "Checks are running", true),
        "pending" => (crate::icons::SCHEDULE, p.muted, "Checks are queued", true),
        "passed" => (
            crate::icons::CHECK_CIRCLE,
            p.success,
            "Checks passed",
            false,
        ),
        "failed" => (crate::icons::CANCEL, p.danger, "Checks failed", false),
        "canceled" => (crate::icons::BLOCK, p.muted, "Checks were canceled", false),
        _ => return None,
    };
    let b = div()
        .id("ci")
        .flex()
        .items_center()
        .justify_center()
        .size(px(30.0))
        .rounded_md()
        .cursor_pointer()
        .hover(move |s| s.bg(p.hover));
    let ic = icon(i, 20.0, color);
    let b = if pulse && !reduced_motion() {
        b.child(
            ic.with_animation(
                "ci-pulse",
                Animation::new(Duration::from_millis(if state == "running" {
                    2000
                } else {
                    3500
                }))
                .repeat(),
                |d, t| d.opacity(0.35 + 0.65 * ((t * std::f32::consts::TAU).sin() * 0.5 + 0.5)),
            ),
        )
    } else {
        b.child(ic)
    };
    Some(tip(
        b,
        format!("{label}. Click to open the checks page."),
        p,
    ))
}

// ---- reusable input
/// A text input: state, rendered bounds (for mouse hit-testing) and drag state in one place.
pub struct Input {
    pub f: TextField,
    pub b: FieldBounds,
    pub dragging: bool,
}
impl Input {
    pub fn new(text: &str) -> Self {
        Input {
            f: TextField::new(text),
            b: new_bounds(),
            dragging: false,
        }
    }
    pub fn multi(text: &str) -> Self {
        Input {
            f: TextField::multi(text),
            b: new_bounds(),
            dragging: false,
        }
    }
}

/// Renders an input's text with caret and selection, ready to place inside a styled box.
pub fn input_text(
    i: &Input,
    focused: bool,
    placeholder: &str,
    p: &Pal,
    secret: bool,
    min_lines: usize,
) -> Div {
    let inner = if i.f.multiline {
        field_multi(&i.f, focused, placeholder, p, min_lines)
    } else if secret {
        let mut m = i.f.clone();
        m.text = "•".repeat(i.f.text.chars().count());
        field_text(&m, focused, placeholder, p)
    } else {
        field_text(&i.f, focused, placeholder, p)
    };
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .cursor_text()
        .text_size(px(14.0))
        .child(bounds_probe(&i.b))
        .child(inner)
}

/// Adds mouse caret placement, drag selection, double/triple click and the text cursor to an input's container.
/// `on_focus` runs on mouse down so the owner can mark the input as the active one.
pub fn wire_input<T: 'static>(
    el: Stateful<Div>,
    cx: &mut Context<T>,
    get: fn(&mut T) -> &mut Input,
    on_focus: fn(&mut T, &mut Context<T>),
    family: SharedString,
    secret: bool,
) -> Stateful<Div> {
    let fam2 = family.clone();
    el.cursor_text()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &gpui::MouseDownEvent, w, cx| {
                on_focus(this, cx);
                let i = get(this);
                i.dragging = true;
                let b = i.b.get();
                if i.f.multiline {
                    let idx = hit_multi(w, &i.f, &family, px(14.0), &b, ev.position);
                    match ev.click_count {
                        2 => i.f.select_word(idx),
                        3.. => i.f.select_all(),
                        _ => i.f.set_cursor(idx, ev.modifiers.shift),
                    }
                } else if secret {
                    let mut m = i.f.clone();
                    m.text = "•".repeat(i.f.text.chars().count());
                    field_mouse_down(&mut m, w, &b, &family, px(14.0), ev);
                    i.f.cursor = m.cursor;
                    i.f.anchor = m.anchor;
                } else {
                    field_mouse_down(&mut i.f, w, &b, &family, px(14.0), ev);
                }
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, w, cx| {
            let i = get(this);
            if ev.pressed_button != Some(MouseButton::Left) {
                i.dragging = false;
                return;
            }
            if !i.dragging {
                return;
            }
            let b = i.b.get();
            if i.f.multiline {
                let idx = hit_multi(w, &i.f, &fam2, px(14.0), &b, ev.position);
                if i.f.anchor.is_none() {
                    i.f.anchor = Some(i.f.cursor);
                }
                i.f.cursor = idx;
            } else if secret {
                let mut m = i.f.clone();
                m.text = "•".repeat(i.f.text.chars().count());
                field_mouse_drag(&mut m, w, &b, &fam2, px(14.0), ev.position.x);
                i.f.cursor = m.cursor;
                i.f.anchor = m.anchor;
            } else {
                field_mouse_drag(&mut i.f, w, &b, &fam2, px(14.0), ev.position.x);
            }
            cx.notify();
        }))
}

// ---- button labels

/// Process-wide "Button labels" setting (set from settings, like [`REDUCED_MOTION`]).
pub static BUTTON_LABELS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// What one toolbar shows at one label level (`perusal_app::labels`).
#[derive(Clone, Copy)]
pub struct Lv {
    level: usize,
    /// Buttons of this toolbar open their tooltips upward (the bar at the bottom of the diff).
    up: bool,
}
impl Lv {
    /// Every label, or none when the setting is off.
    pub fn full() -> Lv {
        let on = BUTTON_LABELS.load(std::sync::atomic::Ordering::Relaxed);
        Lv::at(if on { labels::ALL } else { labels::ICONS })
    }
    pub fn at(level: usize) -> Lv {
        Lv { level, up: false }
    }
    pub fn upward(self) -> Lv {
        Lv { up: true, ..self }
    }
    pub fn shows(self, tier: u8) -> bool {
        labels::shows(self.level, tier)
    }
}

/// The text of a button label (about 12 px medium; follows the UI font and zoom like other interface text).
fn label_text(label: &str) -> Div {
    div()
        .flex_none()
        .whitespace_nowrap()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .child(label.to_string())
}

/// Attaches the tooltip of a button, unless it only repeats the label already on the button.
fn button_tip(
    el: Stateful<Div>,
    tooltip: &str,
    shown: Option<&str>,
    lv: Lv,
    p: &Pal,
) -> Stateful<Div> {
    if shown.is_some_and(|l| l.to_lowercase() == tooltip.to_lowercase()) {
        return el;
    }
    // "upward" is part of the labelled look; with the setting off tooltips are where they always were
    if lv.up && BUTTON_LABELS.load(std::sync::atomic::Ordering::Relaxed) {
        tip_up(el, tooltip.to_string(), p)
    } else {
        tip(el, tooltip.to_string(), p)
    }
}

/// [`icon_btn`] with a label beside the icon when `lv` shows `tier`.
#[allow(clippy::too_many_arguments)]
pub fn lbtn(
    id: impl Into<gpui::ElementId>,
    i: Icon,
    tooltip: &str,
    label: &str,
    tier: u8,
    kind: Btn,
    lv: Lv,
    p: &Pal,
) -> Stateful<Div> {
    let shown = lv.shows(tier).then_some(label);
    let (fg, bg, hv, border) = btn_colors(kind, p);
    let b = div()
        .id(id)
        .h(px(30.0))
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .rounded_md()
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| s.bg(hv))
        .child(icon(i, 18.0, fg));
    let b = match shown {
        Some(l) => b.px(px(7.0)).gap(px(5.0)).child(label_text(l)),
        None => b.w(px(30.0)),
    };
    button_tip(b, tooltip, shown, lv, p)
}

/// A segmented control cell: an icon, plus a label beside it when `lv` shows `tier`.
#[allow(clippy::too_many_arguments)]
pub fn lseg(
    id: impl Into<gpui::ElementId>,
    i: Icon,
    tooltip: &str,
    label: &str,
    tier: u8,
    on: bool,
    lv: Lv,
    p: &Pal,
) -> Stateful<Div> {
    let shown = lv.shows(tier).then_some(label);
    let (fg, hv) = (p.fg, p.hover);
    let ink = if on { fg } else { p.muted };
    let c = div()
        .id(id)
        .px_2()
        .h(px(28.0))
        .flex()
        .items_center()
        .flex_none()
        .cursor_pointer()
        .bg(if on {
            p.hover
        } else {
            gpui::transparent_black()
        })
        .hover(move |s| s.bg(hv))
        .child(icon(i, 17.0, ink));
    let c = match shown {
        Some(l) => c.gap(px(5.0)).child(label_text(l).text_color(ink)),
        None => c,
    };
    button_tip(c, tooltip, shown, lv, p)
}

/// A tooltip drawn above the pointer instead of below it.
struct TipUp {
    text: SharedString,
    p: Pal,
}
impl Render for TipUp {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let h = f32::from(window.rem_size()) * 1.2 + 8.0;
        // GPUI places a tooltip under the pointer and flips it above when it would leave the window: only lift it when it does not.
        let below = f32::from(window.mouse_position().y) + 1.0 + h
            <= f32::from(window.viewport_size().height);
        // (the inset goes on a child: it is ignored on the root of a tooltip)
        div().child(
            div()
                .relative()
                .when(below, |d| d.top(px(-(h + 16.0))))
                .px_2()
                .py(px(4.0))
                .rounded_md()
                .bg(self.p.fg)
                .text_color(self.p.bg)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .child(self.text.clone()),
        )
    }
}
pub fn tip_up(el: Stateful<Div>, text: impl Into<SharedString>, p: &Pal) -> Stateful<Div> {
    let (text, p) = (text.into(), *p);
    el.tooltip(move |_w, cx| -> AnyView {
        cx.new(|_| TipUp {
            text: text.clone(),
            p,
        })
        .into()
    })
}

/// A toolbar that shows as many labels as its width allows. `build(lv, probe)` makes the row at one level. With `probe` the row is
/// only measured: it must be as wide as the toolbar needs (text that may shrink is held at the smallest width it should keep).
/// The row that is drawn (`probe` false) must fill the width (`w_full`). With the setting off this is just the row, as before.
pub fn fit(mut build: impl FnMut(Lv, bool) -> gpui::AnyElement) -> gpui::AnyElement {
    if !BUTTON_LABELS.load(std::sync::atomic::Ordering::Relaxed) {
        return build(Lv::at(labels::ICONS), false);
    }
    Fit {
        // labels do not change a row's height, so the narrowest one gives the toolbar its height
        ghost: build(Lv::at(labels::ICONS), true),
        probes: std::array::from_fn(|l| build(Lv::at(l), true)),
        rows: std::array::from_fn(|l| Some(build(Lv::at(l), false))),
        chosen: None,
    }
    .into_any_element()
}

struct Fit {
    ghost: gpui::AnyElement,
    probes: [gpui::AnyElement; labels::LEVELS],
    rows: [Option<gpui::AnyElement>; labels::LEVELS],
    chosen: Option<gpui::AnyElement>,
}
impl IntoElement for Fit {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl gpui::Element for Fit {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<gpui::ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ()) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.).into();
        style.min_size.width = px(0.).into();
        style.flex_direction = gpui::FlexDirection::Column;
        style.display = gpui::Display::Flex;
        // `ghost` is laid out for its height only and never drawn
        let ghost = self.ghost.request_layout(window, cx);
        (window.request_layout(style, [ghost], cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        use gpui::AvailableSpace as A;
        let mut widths = [0.0f32; labels::LEVELS];
        for (l, probe) in self.probes.iter_mut().enumerate() {
            let s = probe.layout_as_root(gpui::size(A::MaxContent, A::MinContent), window, cx);
            widths[l] = s.width.into();
        }
        let level = labels::pick(bounds.size.width.into(), &widths);
        if let Some(mut row) = self.rows[level].take() {
            row.layout_as_root(
                gpui::size(A::Definite(bounds.size.width), A::MinContent),
                window,
                cx,
            );
            row.prepaint_at(bounds.origin, window, cx);
            self.chosen = Some(row);
        }
    }
    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(row) = &mut self.chosen {
            row.paint(window, cx);
        }
    }
}
