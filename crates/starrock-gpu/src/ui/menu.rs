//! The settings menu's picture: a card with rounded corners. Across the top
//! our name and, when changes wait for the game to start again, how many;
//! down the left a rail of numbered tabs; on the right the tab's rows, each
//! option's value a selector with arrows either side and a dot a choice;
//! under them what the chosen row does and a note; along the bottom the
//! keys to use, a controller's buttons when one was used last.
//!
//! What it shows is a [`View`], plain data made by the settings
//! (`starrock_hle::settings`); the picture is drawn again only when the view
//! changes. The launcher (`apps/starrock`) shows the same picture in its
//! window ([`draw`]), and finds what the mouse points at with [`spots`].

use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

use super::canvas::{Canvas, Font, Rgb, inset, mix, theme};
use super::s;

pub const FACE: &str = "Bahnschrift";
pub const REGULAR: i32 = 400;
pub const SEMIBOLD: i32 = 600;
pub const BOLD: i32 = 700;
const BLACK: Rgb = (0, 0, 0);
/// Our name, over the menu's and at the rail's foot.
const NAME: &str = "STARROCK";

/// Rows of the list shown at once at every scale; a tab with more scrolls.
pub const ROWS: usize = 11;

/// What the menu shows. Text is shown as given (the settings give it in
/// upper case).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// The tabs down the left.
    pub tabs: Vec<Tab>,
    /// The tab shown.
    pub tab: usize,
    /// What the tab holds, under its name.
    pub blurb: String,
    /// The tab's rows.
    pub rows: Vec<Row>,
    /// The chosen row.
    pub at: usize,
    /// The first row shown: kept to show the chosen row of [`ROWS`].
    pub top: usize,
    /// Changes that wait for the game to start again, of every tab.
    pub restarts: usize,
    /// What the chosen row does.
    pub about: String,
    /// A line under it: when a change takes effect, how it stands, or why
    /// one was not made.
    pub note: String,
    /// The note asks to be seen (amber).
    pub warn: bool,
    /// A controller was used last: its buttons in the hints.
    pub pad: bool,
    /// Shown by the launcher, not over the game: a BACK button in the
    /// header (the launcher's, at [`back_box`]) and Escape goes back.
    pub launcher: bool,
}

/// A tab of the rail.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tab {
    pub name: String,
    /// A row of it waits for the game to start again.
    pub waiting: bool,
}

/// A row of the list: an option and its value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub label: String,
    pub value: String,
    pub shade: Shade,
    /// How many values it steps through, and which one it has (a dot each).
    pub choices: usize,
    pub chosen: Option<usize>,
    pub tag: Tag,
}

/// The colour of a value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shade {
    /// The game's own.
    #[default]
    Default,
    /// A choice made.
    Set,
    /// On.
    On,
    /// Off.
    Off,
}

/// A tag before a row's value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tag {
    #[default]
    None,
    /// It applies when the game starts again.
    Restart,
    /// It applies when the game starts again, and was changed in this run.
    Changed,
    /// An environment variable fixes it: it cannot be changed here.
    Fixed,
}

/// The card's size at a scale of `pct`.
pub fn size(pct: u32) -> (u32, u32) {
    (s(940, pct).max(470), s(660, pct).max(330))
}

/// The radius of the card's corners.
pub fn radius(pct: u32) -> u32 {
    s(14, pct).max(6)
}

/// The menu's picture, `w` by `h`, as bytes of `format` in rows `pitch` apart.
pub fn render(
    view: &View,
    w: u32,
    h: u32,
    pct: u32,
    format: DXGI_FORMAT,
    pitch: usize,
) -> Option<Vec<u8>> {
    let mut c = Canvas::new(w, h)?;
    draw(&mut c, view, pct);
    c.pack(format, pitch)
}

/// The menu's picture drawn over all of `c` at a scale of `pct`.
pub fn draw(c: &mut Canvas, view: &View, pct: u32) {
    let (w, h) = (c.width, c.height);
    let l = Layout::new(w, h, pct);
    backdrop(c, &l);
    header(c, &l, view);
    tabs(c, &l, view);
    list(c, &l, view);
    describe(c, &l, view);
    footer(c, &l, view);
    c.card((w, h), radius(pct), l.line as u32, s(3, pct).max(2));
}

/// Where things go on a card `w` by `h` at a scale of `pct`.
pub struct Layout {
    pub pct: u32,
    pub w: i32,
    pub h: i32,
    pub line: i32,
    pub shadow: i32,
    /// The header's bottom, the footer's top, the rail's right edge.
    pub head: i32,
    pub foot: i32,
    pub rail: i32,
    /// The rows' text from and to.
    pub x0: i32,
    pub x1: i32,
    /// The list's top and a row's height.
    pub list: i32,
    pub row: i32,
    /// The description's top and bottom.
    pub desc: (i32, i32),
}

impl Layout {
    pub fn new(w: u32, h: u32, pct: u32) -> Layout {
        let v = |base: u32| s(base, pct) as i32;
        let (w, h) = (w as i32, h as i32);
        let head = v(64);
        let foot = h - v(44);
        let rail = v(212);
        let desc1 = foot - v(14);
        let desc0 = desc1 - v(100);
        Layout {
            pct,
            w,
            h,
            line: (pct / 100).max(1) as i32,
            shadow: (pct / 110).max(1) as i32,
            head,
            foot,
            rail,
            x0: rail + v(28),
            x1: w - v(30),
            list: head + v(62),
            row: v(32),
            desc: (desc0, desc1),
        }
    }

    pub fn v(&self, base: u32) -> i32 {
        s(base, self.pct) as i32
    }

    pub fn font(&self, px: u32, weight: i32) -> Font<'static> {
        Font::new(FACE, self.v(px), weight)
    }
}

/// A button or key in the hints along the bottom.
#[derive(Clone, Copy)]
pub enum Glyph {
    Key(&'static str),
    Up,
    Down,
    Left,
    Right,
    /// A controller's face button.
    Face(char),
    /// A shoulder button: LB or RB.
    Bumper(&'static str),
    /// The D-pad.
    Pad,
}

fn value_colour(shade: Shade) -> Rgb {
    match shade {
        Shade::Default => theme::TEXT,
        Shade::Set => theme::CYAN,
        Shade::On => theme::MINT,
        Shade::Off => theme::MUTED,
    }
}

/// The largest size up to `f`'s at which `text` is no wider than `width`.
pub fn fit(c: &mut Canvas, text: &str, mut f: Font<'static>, width: i32) -> Font<'static> {
    let least = (f.px * 7 / 10).max(8);
    while f.px > least && c.measure(text, f) > width {
        f.px -= 1;
    }
    f
}

/// An arrow head `half` high either side of `cy`, pointing left (`dir` < 0)
/// or right, its tip `half` from `cx`.
pub fn arrow(c: &mut Canvas, cx: i32, cy: i32, half: i32, dir: i32, col: Rgb) {
    let (cx, cy, h) = (cx as f32, cy as f32, half as f32);
    let (tip, base) = (cx + h * 0.55 * dir.signum() as f32, cx - h * 0.55 * dir.signum() as f32);
    c.triangle([(tip, cy), (base, cy - h), (base, cy + h)], col);
}

/// An arrow head pointing up (`dir` < 0) or down.
pub fn arrow_v(c: &mut Canvas, cx: i32, cy: i32, half: i32, dir: i32, col: Rgb) {
    let (cx, cy, h) = (cx as f32, cy as f32, half as f32);
    let (tip, base) = (cy + h * 0.55 * dir.signum() as f32, cy - h * 0.55 * dir.signum() as f32);
    c.triangle([(cx, tip), (cx - h, base), (cx + h, base)], col);
}

/// A tag ending at `right`, centred on `mid`: its left edge.
pub fn tag(
    c: &mut Canvas,
    l: &Layout,
    right: i32,
    mid: i32,
    text: &str,
    col: Rgb,
    strong: bool,
) -> i32 {
    let f = l.font(10, SEMIBOLD);
    let tw = c.measure(text, f);
    let (h, pad) = (l.v(18), l.v(7));
    let (x0, y0) = (right - tw - 2 * pad, mid - h / 2);
    if strong {
        c.fill_round(x0, y0, right, y0 + h, l.v(5), mix(theme::BG, col, 0.2));
    }
    let edge = mix(theme::BG, col, if strong { 0.9 } else { 0.3 });
    c.stroke_round(x0, y0, right, y0 + h, l.v(5), l.line, edge);
    let top = c.top_for(mid, f);
    c.put(x0 + pad, top, text, f, if strong { col } else { mix(theme::BG, col, 0.78) }, 0);
    x0
}

/// A key cap from `x`, centred on `mid`: its width.
pub fn key_cap(c: &mut Canvas, l: &Layout, x: i32, mid: i32, text: &str) -> i32 {
    let f = l.font(10, BOLD);
    let h = l.v(20);
    let lip = l.v(2).max(1);
    let w = (c.measure(text, f) + 2 * l.v(6)).max(h);
    let y0 = mid - h / 2;
    c.fill_round(x, y0, x + w, y0 + h, l.v(4), mix(theme::BG, theme::TEXT, 0.1));
    c.fill_round(x, y0, x + w, y0 + h - lip, l.v(4), mix(theme::BG, theme::TEXT, 0.2));
    let tw = c.measure(text, f);
    let top = c.top_for(y0 + (h - lip) / 2, f);
    c.put(x + (w - tw) / 2, top, text, f, theme::TEXT, 0);
    w
}

/// A hint's glyph from `x`, centred on `mid`: its width.
pub fn glyph(c: &mut Canvas, l: &Layout, x: i32, mid: i32, g: Glyph) -> i32 {
    let h = l.v(20);
    match g {
        Glyph::Key(text) => key_cap(c, l, x, mid, text),
        Glyph::Up | Glyph::Down | Glyph::Left | Glyph::Right => {
            let w = key_cap(c, l, x, mid, "");
            let (cx, cy, half) = (x + w / 2, mid - l.v(1), l.v(4));
            match g {
                Glyph::Up => arrow_v(c, cx, cy, half, -1, theme::TEXT),
                Glyph::Down => arrow_v(c, cx, cy, half, 1, theme::TEXT),
                Glyph::Left => arrow(c, cx, cy, half, -1, theme::TEXT),
                _ => arrow(c, cx, cy, half, 1, theme::TEXT),
            }
            w
        }
        Glyph::Face(letter) => {
            let col = if letter == 'A' { (104, 204, 112) } else { (240, 96, 112) };
            c.dot((x + h / 2) as f32, mid as f32, h as f32, col);
            let f = l.font(11, BOLD);
            let text = letter.to_string();
            let tw = c.measure(&text, f);
            let top = c.top_for(mid, f);
            c.put(x + (h - tw) / 2, top, &text, f, theme::BG, 0);
            h
        }
        Glyph::Bumper(text) => {
            let f = l.font(10, BOLD);
            let w = c.measure(text, f) + 2 * l.v(8);
            let col = mix(theme::BG, theme::TEXT, 0.2);
            c.fill_round(x, mid - h / 2, x + w, mid + h / 2, h / 2, col);
            let top = c.top_for(mid, f);
            c.put(x + l.v(8), top, text, f, theme::TEXT, 0);
            w
        }
        Glyph::Pad => {
            let (arm, long) = (l.v(6), l.v(18));
            let col = mix(theme::BG, theme::TEXT, 0.6);
            let cx = x + h / 2;
            c.fill_round(cx - long / 2, mid - arm / 2, cx + long / 2, mid + arm / 2, l.v(1), col);
            c.fill_round(cx - arm / 2, mid - long / 2, cx + arm / 2, mid + long / 2, l.v(1), col);
            h
        }
    }
}

/// The rail's shade, darker than the card.
fn rail_shade() -> Rgb {
    mix(theme::BG, BLACK, 0.3)
}

/// The card's grounds: the header with a soft neon glow under its edge, the
/// rail, the footer, and the lines between them.
fn backdrop(c: &mut Canvas, l: &Layout) {
    c.clear(theme::BG);
    glow(c, l.pct);
    let (w, h) = (l.w as u32, l.h as u32);
    let r = radius(l.pct);
    c.fill_rect(0, l.head as u32, l.rail as u32, l.foot as u32, rail_shade());
    let foot = mix(theme::BG, BLACK, 0.42);
    for y in l.foot as u32..h {
        let i = inset(y, h, r);
        c.fill_rect(i, y, w - i, y + 1, foot);
    }
    let line = l.line as u32;
    c.fill_rect(0, l.head as u32, w, l.head as u32 + line, theme::DIVIDER);
    c.fill_rect(0, l.foot as u32, w, l.foot as u32 + line, theme::DIVIDER);
    c.fill_rect(l.rail as u32, l.head as u32, l.rail as u32 + line, l.foot as u32, theme::DIVIDER);
}

/// The soft neon glow under the top edge of a card all of `c`, at a scale
/// of `pct`.
pub fn glow(c: &mut Canvas, pct: u32) {
    let (w, h) = (c.width, c.height);
    let r = radius(pct);
    let bar = s(3, pct).max(2) as i32;
    let glow = s(46, pct) as i32;
    let edge: Vec<Rgb> =
        (0..w).map(|x| mix(theme::PINK, theme::CYAN, x as f32 / w as f32)).collect();
    for y in bar..bar + glow {
        let t = 1.0 - (y - bar) as f32 / glow as f32;
        let i = inset(y as u32, h, r);
        // Runs of one colour are drawn together.
        let mut x = i;
        while x < w - i {
            let col = mix(theme::BG, edge[x as usize], 0.09 * t * t);
            let mut end = x + 1;
            while end < w - i && mix(theme::BG, edge[end as usize], 0.09 * t * t) == col {
                end += 1;
            }
            c.fill_rect(x, y as u32, end, y as u32 + 1, col);
            x = end;
        }
    }
}

/// The launcher's BACK button in the header, (x0, y0, x1, y1) on a card at
/// a scale of `pct`: the header's text starts after it.
pub fn back_box(pct: u32) -> [i32; 4] {
    let v = |base: u32| s(base, pct) as i32;
    [v(18), v(15), v(112), v(51)]
}

/// Our name and the menu's, and on the right whether changes wait for a
/// restart.
fn header(c: &mut Canvas, l: &Layout, view: &View) {
    let x = if view.launcher { back_box(l.pct)[2] + l.v(18) } else { l.v(26) };
    let kicker = l.font(11, BOLD);
    let top = c.top_for(l.v(22), kicker);
    c.put(x, top, NAME, kicker, theme::PINK, 0);
    let title = l.font(22, BOLD);
    let top = c.top_for(l.v(42), title);
    c.put(x, top, "SETTINGS", title, theme::TEXT, l.shadow);
    let mid = l.v(34);
    let right = l.w - l.v(26);
    if view.restarts > 0 {
        let n = view.restarts;
        let need = if n == 1 { "CHANGE NEEDS" } else { "CHANGES NEED" };
        let text = format!("{n} {need} A RESTART");
        let x0 = tag(c, l, right, mid, &text, theme::AMBER, true);
        c.dot((x0 - l.v(10)) as f32, mid as f32, l.v(7) as f32, theme::AMBER);
    } else {
        let f = l.font(11, SEMIBOLD);
        let text = "CHANGES SAVE BY THEMSELVES";
        let tw = c.measure(text, f);
        let top = c.top_for(mid, f);
        c.put(right - tw, top, text, f, theme::MUTED, 0);
        c.dot((right - tw - l.v(10)) as f32, mid as f32, l.v(6) as f32, theme::MINT);
    }
}

/// The rail: a numbered tab each, the one shown lit, an amber dot on those
/// with a change waiting for a restart; our name at its foot.
fn tabs(c: &mut Canvas, l: &Layout, view: &View) {
    for (p, t) in view.tabs.iter().enumerate() {
        let [x0, y0, x1, y1] = tab_box(l, p);
        let mid = y0 + (y1 - y0) / 2;
        let chosen = p == view.tab;
        if chosen {
            c.fill_round(x0, y0, x1, y1, l.v(8), theme::ROW_HI);
            c.fill_round(x0, y0 + l.v(10), x0 + l.v(3), y1 - l.v(10), l.v(2), theme::PINK);
        }
        let number = l.font(11, SEMIBOLD);
        let top = c.top_for(mid, number);
        let col = if chosen { theme::PINK } else { mix(theme::BG, theme::MUTED, 0.7) };
        c.put(x0 + l.v(16), top, &format!("{:02}", p + 1), number, col, 0);
        let dot = x1 - l.v(14);
        let weight = if chosen { BOLD } else { SEMIBOLD };
        let name = fit(c, &t.name, l.font(15, weight), dot - l.v(10) - x0 - l.v(42));
        let top = c.top_for(mid, name);
        let col = if chosen { theme::TEXT } else { theme::LABEL };
        c.put(x0 + l.v(42), top, &t.name, name, col, if chosen { l.shadow } else { 0 });
        if t.waiting {
            c.dot(dot as f32, mid as f32, l.v(6) as f32, theme::AMBER);
        }
    }
    let f = l.font(12, BOLD);
    let top = c.top_for(l.foot - l.v(28), f);
    c.put(l.v(26), top, NAME, f, mix(theme::BG, theme::LABEL, 0.75), 0);
}

/// Where tab `p` of the rail is: (x0, y0, x1, y1).
fn tab_box(l: &Layout, p: usize) -> [i32; 4] {
    let (tall, gap) = (l.v(42), l.v(4));
    let y0 = l.head + l.v(16) + p as i32 * (tall + gap);
    [l.v(12), y0, l.rail - l.v(12), y0 + tall]
}

/// The box of a row of the list at `y`, (x0, y0, x1, y1), and the middles
/// of its value's two arrows.
fn row_box(l: &Layout, y: i32) -> ([i32; 4], (i32, i32)) {
    let (sx0, sx1) = selector(l);
    ([l.x0 - l.v(14), y + l.v(2), l.x1 + l.v(10), y + l.row - l.v(2)], (sx0 + l.v(8), sx1 - l.v(8)))
}

/// Where a row's value, its arrows either side, goes from and to.
fn selector(l: &Layout) -> (i32, i32) {
    (l.x1 - l.v(250), l.x1)
}

/// What the mouse can point at on the menu's picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    /// A tab of the rail.
    Tab(usize),
    /// A row of the list, by its index in the view's rows.
    Row(usize),
    /// The arrow before a row's value, and the one after it.
    Less(usize),
    More(usize),
    /// The launcher's BACK button ([`back_box`]).
    Back,
}

/// Where each [`Spot`] of `view` lies on its picture `w` by `h` at a scale
/// of `pct`, the rows shown only: (spot, [x0, y0, x1, y1]). A row's arrows
/// come before the row they lie in: the first that holds a point is the
/// one meant. An arrow's box is centred on it, and wide: a quarter of the
/// value's width (the right one's reaches past the row a little).
pub fn spots(view: &View, w: u32, h: u32, pct: u32) -> Vec<(Spot, [i32; 4])> {
    let l = Layout::new(w, h, pct);
    let mut out = Vec::new();
    if view.launcher {
        out.push((Spot::Back, back_box(pct)));
    }
    for p in 0..view.tabs.len() {
        out.push((Spot::Tab(p), tab_box(&l, p)));
    }
    let total = view.rows.len();
    let first = first_shown(view.top, view.at, total);
    let (sx0, sx1) = selector(&l);
    let reach = (sx1 - sx0) / 8;
    for k in first..total.min(first + ROWS) {
        let ([x0, y0, x1, y1], (less, more)) = row_box(&l, l.list + (k - first) as i32 * l.row);
        out.push((Spot::Less(k), [less - reach, y0, less + reach, y1]));
        out.push((Spot::More(k), [more - reach, y0, more + reach, y1]));
        out.push((Spot::Row(k), [x0, y0, x1, y1]));
    }
    out
}

/// The first row shown: `top` moved as little as keeps `at` in view.
pub fn first_shown(top: usize, at: usize, total: usize) -> usize {
    let mut top = top.min(at);
    if at >= top + ROWS {
        top = at + 1 - ROWS;
    }
    top.min(total.saturating_sub(ROWS))
}

/// The tab's name and what it holds, its rows, and a bar at the side when
/// they do not all fit.
fn list(c: &mut Canvas, l: &Layout, view: &View) {
    let name = view.tabs.get(view.tab).map_or("", |t| t.name.as_str());
    let f = l.font(20, BOLD);
    let top = c.top_for(l.head + l.v(24), f);
    c.put(l.x0, top, name, f, theme::TEXT, l.shadow);
    let f = fit(c, &view.blurb, l.font(12, REGULAR), l.x1 - l.x0);
    let top = c.top_for(l.head + l.v(45), f);
    c.put(l.x0, top, &view.blurb, f, theme::MUTED, 0);

    let total = view.rows.len();
    let first = first_shown(view.top, view.at, total);
    for (k, row) in view.rows.iter().enumerate().skip(first).take(ROWS) {
        let y = l.list + (k - first) as i32 * l.row;
        draw_row(c, l, y, row, k == view.at);
    }
    if total > ROWS {
        let (x0, x1) = (l.w - l.v(13), l.w - l.v(9));
        let (y0, y1) = (l.list + l.v(4), l.list + ROWS as i32 * l.row - l.v(4));
        c.fill_round(x0, y0, x1, y1, l.v(2), mix(theme::BG, theme::MUTED, 0.18));
        let span = (y1 - y0) as f32;
        let t0 = y0 + (span * first as f32 / total as f32).round() as i32;
        let t1 = y0 + (span * (first + ROWS) as f32 / total as f32).round() as i32;
        c.fill_round(x0, t0, x1, t1, l.v(2), mix(theme::BG, theme::CYAN, 0.7));
    }
}

/// A row of the list at `y`, lit when `chosen`.
fn draw_row(c: &mut Canvas, l: &Layout, y: i32, row: &Row, chosen: bool) {
    let ([x0, y0, x1, y1], (less, more)) = row_box(l, y);
    let mid = (y0 + y1) / 2;
    if chosen {
        c.fill_round(x0, y0, x1, y1, l.v(7), theme::ROW_HI);
        c.stroke_round(x0, y0, x1, y1, l.v(7), l.line, mix(theme::BG, theme::PINK, 0.4));
        c.fill_round(x0 + l.v(4), y0 + l.v(7), x0 + l.v(7), y1 - l.v(7), l.v(2), theme::PINK);
    }
    let fixed = row.tag == Tag::Fixed;

    // The selector first: the label gets the room it leaves.
    let (sx0, sx1) = selector(l);
    let arrows = if chosen && !fixed { theme::CYAN } else { mix(theme::BG, theme::MUTED, 0.55) };
    arrow(c, less, mid, l.v(5), -1, arrows);
    arrow(c, more, mid, l.v(5), 1, arrows);
    let dots = row.choices >= 2;
    let text_mid = if dots { mid - l.v(4) } else { mid };
    let f = fit(c, &row.value, l.font(14, SEMIBOLD), sx1 - sx0 - l.v(44));
    let tw = c.measure(&row.value, f);
    let top = c.top_for(text_mid, f);
    c.put((sx0 + sx1 - tw) / 2, top, &row.value, f, value_colour(row.shade), l.shadow);
    if dots {
        let d = l.v(4).max(3) as f32;
        let gap = (l.v(10) as f32).min((sx1 - sx0 - l.v(70)) as f32 / row.choices as f32);
        let start = (sx0 + sx1) as f32 / 2.0 - gap * (row.choices - 1) as f32 / 2.0;
        let dy = (mid + l.v(9)) as f32;
        for k in 0..row.choices {
            let cx = start + gap * k as f32;
            if row.chosen == Some(k) {
                let on =
                    if chosen && !fixed { theme::PINK } else { mix(theme::BG, theme::CYAN, 0.75) };
                c.pill(cx, dy, d + gap * 0.55, d, on);
            } else {
                c.dot(cx, dy, d, mix(theme::BG, theme::MUTED, 0.38));
            }
        }
    }
    let room = match row.tag {
        Tag::None => sx0,
        Tag::Restart => tag(c, l, sx0 - l.v(14), mid, "RESTART", theme::MUTED, false) - l.v(6),
        Tag::Changed => tag(c, l, sx0 - l.v(14), mid, "RESTART", theme::AMBER, true) - l.v(6),
        Tag::Fixed => tag(c, l, sx0 - l.v(14), mid, "FIXED", theme::CYAN, false) - l.v(6),
    };

    // The label, and an amber dot after it when its change waits.
    let colour = if chosen { theme::TEXT } else { theme::LABEL };
    let weight = if chosen { SEMIBOLD } else { REGULAR };
    let f = fit(c, &row.label, l.font(15, weight), room - l.x0 - l.v(24));
    let top = c.top_for(mid, f);
    c.put(l.x0, top, &row.label, f, colour, if chosen { l.shadow } else { 0 });
    if row.tag == Tag::Changed {
        let lw = c.measure(&row.label, f);
        c.dot((l.x0 + lw + l.v(10)) as f32, mid as f32, l.v(6) as f32, theme::AMBER);
    }
}

/// What the chosen row does, under the list: its name, what it does, and
/// the note, two lines at most, at the bottom.
fn describe(c: &mut Canvas, l: &Layout, view: &View) {
    let (y0, y1) = l.desc;
    let (x0, x1) = (l.x0 - l.v(14), l.x1 + l.v(10));
    let colour = if view.warn { theme::AMBER } else { theme::CYAN };
    c.fill_round(x0, y0, x1, y1, l.v(10), theme::GRAPH_BG);
    c.fill_round(x0, y0 + l.v(14), x0 + l.v(3), y1 - l.v(14), l.v(2), colour);
    let heading = view.rows.get(view.at).map_or("", |r| r.label.as_str());
    let f = l.font(11, BOLD);
    let top = c.top_for(y0 + l.v(17), f);
    c.put(l.x0, top, heading, f, colour, 0);
    let width = l.x1 - l.x0;
    let nf = l.font(12, SEMIBOLD);
    let mut note = c.wrap(&view.note, nf, width);
    note.truncate(2);
    let af = l.font(13, REGULAR);
    let about = c.wrap(&view.about, af, width);
    let room = if note.len() > 1 { 2 } else { 3 };
    for (k, line) in about.iter().take(room).enumerate() {
        let top = c.top_for(y0 + l.v(36) + k as i32 * l.v(16), af);
        c.put(l.x0, top, line, af, theme::LABEL, 0);
    }
    let note_colour = if view.warn { theme::AMBER } else { theme::MUTED };
    let last = y1 - l.v(14);
    for (k, line) in note.iter().enumerate() {
        let mid = last - (note.len() - 1 - k) as i32 * l.v(15);
        let top = c.top_for(mid, nf);
        c.put(l.x0, top, line, nf, note_colour, 0);
    }
}

/// The keys to use, along the bottom: a controller's when one was used last.
fn footer(c: &mut Canvas, l: &Layout, view: &View) {
    let hints: Vec<(Vec<Glyph>, &str)> = if view.pad {
        vec![
            (vec![Glyph::Pad], "CHOOSE AND ADJUST"),
            (vec![Glyph::Bumper("LB"), Glyph::Bumper("RB")], "CATEGORY"),
            (vec![Glyph::Face('B')], "CLOSE"),
        ]
    } else {
        vec![
            (vec![Glyph::Up, Glyph::Down], "CHOOSE"),
            (vec![Glyph::Left, Glyph::Right], "ADJUST"),
            (vec![Glyph::Key("Q"), Glyph::Key("E")], "CATEGORY"),
            if view.launcher {
                (vec![Glyph::Key("ESC")], "BACK")
            } else {
                (vec![Glyph::Key("ESC"), Glyph::Key("F1")], "CLOSE")
            },
        ]
    };
    let mid = l.foot + (l.h - l.foot) / 2;
    let words = l.font(11, SEMIBOLD);
    let mut x = l.v(26);
    for (glyphs, text) in hints {
        for g in glyphs {
            x += glyph(c, l, x, mid, g) + l.v(4);
        }
        let top = c.top_for(mid, words);
        c.put(x + l.v(2), top, text, words, theme::LABEL, 0);
        x += l.v(2) + c.measure(text, words) + l.v(20);
    }
    shader_credit(c, l, x);
}

/// Shared credit at the right edge of the launcher and in-game settings footers.
/// Return the space it occupies so other hints can fit beside it.
pub fn shader_credit(c: &mut Canvas, l: &Layout, x: i32) -> i32 {
    let words = l.font(11, SEMIBOLD);
    let names = "hotjer & shadowdog";
    let label = "Shader fixes";
    let name_x = l.w - l.v(26) - c.measure(names, words);
    let label_x = name_x - l.v(7) - c.measure(label, words);
    let top = c.top_for(l.foot + (l.h - l.foot) / 2, words);
    if label_x >= x {
        c.put(label_x, top, label, words, theme::MUTED, 0);
    }
    if name_x >= x {
        c.put(name_x, top, names, words, theme::CYAN, 0);
    }
    label_x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chosen_row_stays_in_view() {
        assert_eq!(first_shown(0, 3, 40), 0);
        assert_eq!(first_shown(0, ROWS, 40), 1);
        assert_eq!(first_shown(20, 5, 40), 5);
        assert_eq!(first_shown(39, 39, 40), 40 - ROWS);
        assert_eq!(first_shown(4, 2, 5), 0);
    }

    /// The card as a .bmp, with grey where the game would show outside its
    /// rounded corners.
    fn write_bmp(path: &std::path::Path, px: &[u8], (w, h): (u32, u32), pct: u32) {
        let pitch = (w * 4) as usize;
        let mut img = vec![0x40u8; px.len()];
        for (top, bottom, left, right) in super::super::canvas::card_rows(radius(pct), (w, h)) {
            for y in top..bottom {
                let a = y as usize * pitch + left as usize * 4;
                let b = y as usize * pitch + right as usize * 4;
                img[a..b].copy_from_slice(&px[a..b]);
            }
        }
        let mut f = Vec::new();
        f.extend_from_slice(b"BM");
        for v in [54 + img.len() as u32, 0, 54, 40, w, (-(h as i32)) as u32] {
            f.extend_from_slice(&v.to_le_bytes());
        }
        f.extend_from_slice(&1u16.to_le_bytes());
        f.extend_from_slice(&32u16.to_le_bytes());
        for v in [0u32, img.len() as u32, 2835, 2835, 0, 0] {
            f.extend_from_slice(&v.to_le_bytes());
        }
        f.extend_from_slice(&img);
        std::fs::write(path, f).unwrap();
    }

    /// No tag, short.
    const NONE: Tag = Tag::None;

    fn row(label: &str, value: &str, shade: Shade, (choices, at): (usize, usize), tag: Tag) -> Row {
        let (label, value) = (label.to_owned(), value.to_owned());
        Row { label, value, shade, choices, chosen: Some(at), tag }
    }

    fn tabs(waiting: usize) -> Vec<Tab> {
        ["DISPLAY", "PICTURE", "FRAMES", "RAY TRACING", "GAME QUALITY"]
            .iter()
            .enumerate()
            .map(|(k, name)| Tab { name: (*name).to_owned(), waiting: k == waiting })
            .collect()
    }

    /// Hand-made views of each tab: a changed RESTART row, a FIXED row, a
    /// long list scrolled, a controller's hints.
    fn views() -> Vec<(&'static str, View)> {
        let mut out = Vec::new();
        let display = View {
            tabs: tabs(0),
            tab: 0,
            blurb: "THE PICTURE'S SIZE, FRAME RATE AND GAMMA".to_owned(),
            rows: vec![
                row("RESOLUTION", "2560X1440", Shade::Set, (6, 2), Tag::Changed),
                row("FRAME RATE LIMIT", "UNLIMITED", Shade::Set, (8, 7), Tag::None),
                row("SYNC INTERVAL", "DEFAULT (1)", Shade::Default, (5, 0), Tag::None),
                row("GAMMA", "DEFAULT (15)", Shade::Default, (32, 0), Tag::None),
            ],
            at: 0,
            top: 0,
            restarts: 1,
            about: "THE SIZE THE GAME DRAWS ITS PICTURE AT: ITS WINDOW AND ITS BACK BUFFERS. A \
                    NEW SIZE APPLIES AT THE NEXT START, WHICH THEN PREPARES ITS SHADERS ONCE."
                .to_owned(),
            note: "CHANGED: APPLIES WHEN THE GAME STARTS AGAIN".to_owned(),
            warn: true,
            pad: false,
            launcher: false,
        };
        out.push(("menu-display", display.clone()));
        let picture = View {
            tabs: tabs(usize::MAX),
            tab: 1,
            blurb: "UPSCALING, SHARPENING, ANTI-ALIASING, MOTION BLUR AND TEXTURES".to_owned(),
            rows: vec![
                row("UPSCALER", "DLSS", Shade::Set, (4, 2), Tag::Fixed),
                row("UPSCALER MODE", "DEFAULT (PERFORMANCE)", Shade::Default, (5, 0), Tag::None),
                row("SHARPENING", "OFF", Shade::Off, (12, 1), Tag::None),
                row("RENDER SCALE", "DEFAULT (1/1)", Shade::Default, (12, 0), Tag::None),
                row("ANTI-ALIASING (TAA)", "1", Shade::Set, (4, 2), Tag::None),
                row("MOTION BLUR", "ON", Shade::On, (3, 2), Tag::None),
                row("MOTION BLUR LIMIT", "DEFAULT (16)", Shade::Default, (7, 0), Tag::None),
                row("MOTION BLUR STRENGTH", "0.75", Shade::Set, (7, 3), Tag::None),
                row("TEXTURE DETAIL", "2 LEVELS DOWN", Shade::Set, (4, 3), Tag::None),
            ],
            at: 0,
            restarts: 0,
            about: "WHAT UPSCALES THE PICTURE: NVIDIA DLSS, OR AMD FSR (FSR 4 ON THE CARDS THAT \
                    HAVE IT, ELSE FSR 3.1). OFF: THE GAME'S OWN, WHICH DRAWS AT TWO THIRDS OF THE \
                    OUTPUT SIZE."
                .to_owned(),
            note: "FIXED BY STARROCK_UPSCALER=DLSS AT THE START: IT CANNOT BE CHANGED HERE"
                .to_owned(),
            warn: true,
            ..display.clone()
        };
        out.push(("menu-picture", picture.clone()));
        let frames = View {
            tab: 2,
            blurb: "FRAME GENERATION AND NVIDIA REFLEX".to_owned(),
            rows: vec![
                row("FRAME GENERATION", "2X", Shade::Set, (5, 2), Tag::None),
                row("FRAME GENERATOR", "DEFAULT (DLSS, ELSE FSR)", Shade::Default, (3, 0), NONE),
                row("NVIDIA REFLEX", "BOOST", Shade::Set, (4, 3), Tag::None),
            ],
            at: 1,
            about: "WHAT MAKES THOSE PICTURES: NVIDIA DLSS FRAME GENERATION (RTX 40 AND 50 \
                    CARDS) OR AMD FSR'S (ANY CARD). EITHER WORKS WITH EITHER UPSCALER."
                .to_owned(),
            note: "SAVED AS YOU CHANGE IT. APPLIES AT ONCE. DLSS GENERATES 1 TO EACH FRAME (2X); \
                   STREAMLINE SHOWS AND PACES THEM."
                .to_owned(),
            warn: false,
            ..picture.clone()
        };
        out.push(("menu-frames", frames.clone()));
        let rt = View {
            tabs: tabs(3),
            tab: 3,
            blurb: "THE GAME'S RAY TRACING. NOT ALL OF IT IS TESTED.".to_owned(),
            rows: vec![
                row("RAY TRACING", "OFF", Shade::Off, (3, 1), Tag::Changed),
                row("RAY-TRACED SUN SHADOWS", "HIGH", Shade::Set, (5, 3), Tag::None),
                row("RAY-TRACED LOCAL SHADOWS", "DEFAULT (ULTRA)", Shade::Default, (5, 0), NONE),
                row("RAY-TRACED DISTANT LIGHTS", "ON", Shade::On, (3, 2), Tag::None),
                row("RAY-TRACED MOVING SHADOWS", "DEFAULT", Shade::Default, (3, 0), Tag::None),
                row("RAY TRACING STRUCTURES", "LOW", Shade::Set, (5, 1), Tag::None),
            ],
            at: 1,
            restarts: 2,
            about: "RAY-TRACED SHADOWS OF THE SUN.".to_owned(),
            note: "SAVED AS YOU CHANGE IT. APPLIES AT ONCE".to_owned(),
            ..frames.clone()
        };
        out.push(("menu-ray-tracing", rt.clone()));
        let names = [
            "SUN SHADOW QUALITY",
            "GLOBAL ILLUMINATION QUALITY",
            "LIGHTING QUALITY",
            "LOCAL SHADOW QUALITY",
            "MIRROR QUALITY",
            "PARTICLE QUALITY",
            "REFLECTION QUALITY",
            "SUBSURFACE SCATTERING",
            "TESSELLATION",
            "VOLUMETRICS QUALITY",
            "WATER QUALITY",
            "ASYNCHRONOUS COMPUTE",
            "LIGHT THROUGH THIN SURFACES",
            "DAMAGE MODELS",
            "DECAL QUALITY",
            "DECORATION TEXTURE SHIFT",
            "DEEP SURFACE QUALITY",
            "SUN SCREEN-SPACE SHADOWS",
            "FUR DISPLAY QUALITY",
            "GRASS DETAIL DISTANCE",
            "TEXTURE DISTANCE, HIGH MAT.",
        ];
        let quality = View {
            tabs: tabs(usize::MAX),
            tab: 4,
            blurb: "THE GAME'S OWN QUALITY SETTINGS. NOT ALL OF THEM ARE TESTED.".to_owned(),
            rows: names
                .iter()
                .enumerate()
                .map(|(k, n)| {
                    let restart = if k % 4 == 1 { Tag::Restart } else { Tag::None };
                    let value = if k % 3 == 0 { "DEFAULT" } else { "MEDIUM" };
                    row(n, value, Shade::Default, (5, k % 3), restart)
                })
                .collect(),
            at: 15,
            top: 0,
            restarts: 0,
            about: "QUALITY OF DEEP SURFACES (SNOW, MUD, SAND THAT DEFORMS).".to_owned(),
            note: "SAVED AS YOU CHANGE IT. APPLIES AT ONCE; THE GAME REMAKES ITS PICTURE'S \
                   RESOURCES"
                .to_owned(),
            warn: false,
            pad: false,
            ..rt.clone()
        };
        out.push(("menu-game-quality", quality.clone()));
        let pad = View { at: names.len() - 1, top: 4, pad: true, ..quality };
        out.push(("menu-game-quality-pad", pad));
        out
    }

    /// Writes the menu in a few states to `STARROCK_UI_PREVIEW` (a folder)
    /// as .bmp files, at 117 and 234, to look at them without the game.
    #[test]
    #[ignore = "writes pictures; run with STARROCK_UI_PREVIEW=<folder>"]
    fn preview() {
        let Some(dir) = std::env::var_os("STARROCK_UI_PREVIEW") else { return };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let format = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
        for pct in [117, 234] {
            let (w, h) = size(pct);
            for (name, view) in views() {
                let px = render(&view, w, h, pct, format, (w * 4) as usize).unwrap();
                write_bmp(&dir.join(format!("{name}-{pct}.bmp")), &px, (w, h), pct);
            }
        }
    }
}
