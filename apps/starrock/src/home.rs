//! The launcher's pictures, drawn on the engine's canvas in the settings
//! menu's look (`starrock_gpu::ui`): HOME, and SETTINGS, which is the menu
//! itself ([`menu::draw`]) with the launcher's BACK button and the mouse's
//! marks over it.
//!
//! HOME, top to bottom: our name and how things stand; the game (a first
//! step with one big button while there is none, else a small card with
//! CHANGE); each problem large, with what to do about it; what stopped the
//! game last; the checks that passed, small; the buttons, LAUNCH the big
//! one; the keys along the bottom. Sizes are the menu's units (a card 940
//! by 660 at 100), scaled by the window's scale.

use starrock_gpu::ui::canvas::{Canvas, Rgb, mix, theme};
use starrock_gpu::ui::menu::{self, BOLD, Glyph, Layout, REGULAR, SEMIBOLD, Spot};

use crate::app::{App, Button, Notice, Screen, Target};
use crate::checks::Mark;
use crate::places::GAME_EXE;

const BLACK: Rgb = (0, 0, 0);
const WHITE: Rgb = (255, 255, 255);

/// Where HOME's parts go.
pub struct Home {
    pub buttons: Vec<(Button, [i32; 4])>,
    /// The first step's card, or the game's.
    pub step: Option<[i32; 4]>,
    pub game: Option<[i32; 4]>,
    /// What stopped the game last.
    pub notice: Option<[i32; 4]>,
    /// The checks with a problem, by index, and their cards.
    pub problems: Vec<(usize, [i32; 4])>,
    /// The middle of the row of passed checks, if there is room for it.
    pub passed: Option<i32>,
    /// The line over the buttons.
    pub line: i32,
}

/// HOME's parts for `app` on a picture `w` by `h` at a scale of `pct`.
pub fn layout(app: &App, w: u32, h: u32, pct: u32) -> Home {
    let l = Layout::new(w, h, pct);
    let (x0, x1) = (l.v(30), l.w - l.v(30));
    let mut buttons = Vec::new();
    let mut y = l.v(122);
    let gap = l.v(12);
    let (mut step, mut game) = (None, None);
    if app.game_found().is_none() {
        let card = [x0, y, x1, y + l.v(172)];
        let b = [x0 + l.v(26), y + l.v(106), x0 + l.v(26) + l.v(300), y + l.v(154)];
        buttons.push((Button::Choose, b));
        let link = [b[2] + l.v(24), y + l.v(132), b[2] + l.v(24) + l.v(250), y + l.v(156)];
        buttons.push((Button::ChooseFile, link));
        step = Some(card);
        y = card[3] + gap;
    } else {
        let card = [x0, y, x1, y + l.v(76)];
        buttons.push((Button::Choose, [x1 - l.v(16) - l.v(150), y + l.v(16), x1 - l.v(16), y + l.v(60)]));
        game = Some(card);
        y = card[3] + gap;
    }
    // The buttons along the bottom, LAUNCH the big one on the right.
    let bottom = l.foot - l.v(22);
    let launch = [x1 - l.v(220), bottom - l.v(68), x1, bottom];
    let mid = (launch[1] + launch[3]) / 2;
    if app.game_found().is_some() {
        buttons.push((app.primary(), launch));
    }
    let mut bx = x0;
    for (b, width) in [(Button::Settings, 100), (Button::Log, 58), (Button::Saves, 72), (Button::Scan, 129), (Button::MemorySaver, 203)] {
        buttons.push((b, [bx, mid - l.v(23), bx + l.v(width), mid + l.v(23)]));
        bx += l.v(width) + l.v(10);
    }
    let line = launch[1] - l.v(20);
    let end = line - l.v(18);

    let notice = match app.notice {
        Some(Notice::Stopped(_) | Notice::NotStarted(_) | Notice::ShaderError(_) | Notice::SettingsError(_) | Notice::ScanResult(..)) => {
            let card = [x0, y, x1, y + l.v(78)];
            y = card[3] + gap;
            Some(card)
        }
        _ => None,
    };
    let bad: Vec<usize> = (0..app.checks.len()).filter(|&i| app.checks[i].mark != Mark::Good).collect();
    let mut problems = Vec::new();
    if !bad.is_empty() {
        let n = bad.len() as i32;
        let tall = ((end - y - (n - 1) * gap) / n).min(l.v(60)).max(l.v(30));
        for &i in &bad {
            problems.push((i, [x0, y, x1, y + tall]));
            y += tall + gap;
        }
    }
    let passed = (bad.len() < app.checks.len() && y + l.v(26) <= end).then_some(y + l.v(13));
    Home { buttons, step, game, notice, problems, passed, line }
}

/// The launcher's picture of `app`, `w` by `h` at a scale of `pct`.
pub fn render(app: &App, w: u32, h: u32, pct: u32) -> Option<Canvas> {
    let mut c = Canvas::new(w, h)?;
    match (app.screen, app.view()) {
        (Screen::Settings, Some(view)) => {
            menu::draw(&mut c, &view, pct);
            settings_marks(&mut c, app, &view, pct);
        }
        _ => home(&mut c, app, pct),
    }
    Some(c)
}

/// How a button looks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    /// The main action: pink to cyan.
    Main,
    Plain,
    /// One to look at now (the log after an error).
    Alert,
    /// LAUNCH while the game runs.
    Running,
}

/// A rounded box filled pink to cyan from left to right, `t0` to `t1` of
/// the way, `toward` laid over it by `by`.
fn gradient(c: &mut Canvas, [x0, y0, x1, y1]: [i32; 4], r: i32, (t0, t1): (f32, f32), toward: Rgb, by: f32) {
    let at = |t: f32| mix(mix(theme::PINK, theme::CYAN, t), toward, by);
    // The round ends in the colours of the ends; the straight part between
    // them a column at a time.
    c.fill_round(x0, y0, x0 + 2 * r + 2, y1, r, at(t0));
    c.fill_round(x1 - 2 * r - 2, y0, x1, y1, r, at(t1));
    let span = (x1 - x0).max(1) as f32;
    for x in x0 + r..x1 - r {
        let t = t0 + (t1 - t0) * (x - x0) as f32 / span;
        c.fill_rect(x as u32, y0.max(0) as u32, x as u32 + 1, y1.max(0) as u32, at(t));
    }
}

/// A button over `r` saying `text` in `size`.
#[allow(clippy::too_many_arguments)]
fn button(c: &mut Canvas, l: &Layout, r: [i32; 4], text: &str, size: u32, style: Style, live: bool, (hover, pressed, focus): (bool, bool, bool)) {
    let [x0, mut y0, x1, mut y1] = r;
    let radius = l.v(9).min((y1 - y0) / 2);
    if pressed {
        // Pushed in a little.
        y0 += l.line;
        y1 += l.line;
    }
    let ink = match (style, live) {
        (Style::Running, _) => {
            c.fill_round(x0, y0, x1, y1, radius, mix(theme::BG, theme::MINT, 0.14));
            c.stroke_round(x0, y0, x1, y1, radius, l.line, mix(theme::BG, theme::MINT, 0.7));
            theme::MINT
        }
        (_, false) => {
            c.fill_round(x0, y0, x1, y1, radius, mix(theme::BG, theme::TEXT, 0.035));
            c.stroke_round(x0, y0, x1, y1, radius, l.line, theme::DIVIDER);
            mix(theme::BG, theme::MUTED, 0.6)
        }
        (Style::Main, true) => {
            let (toward, by) = if pressed {
                (BLACK, 0.22)
            } else if hover {
                (WHITE, 0.16)
            } else {
                (BLACK, 0.0)
            };
            gradient(c, [x0, y0, x1, y1], radius, (0.0, 1.0), toward, by);
            theme::BG
        }
        (Style::Alert, true) => {
            let fill = if pressed { 0.32 } else if hover { 0.26 } else { 0.18 };
            c.fill_round(x0, y0, x1, y1, radius, mix(theme::BG, theme::CORAL, fill));
            c.stroke_round(x0, y0, x1, y1, radius, l.line, theme::CORAL);
            if hover { WHITE } else { theme::CORAL }
        }
        (Style::Plain, true) => {
            let fill = if pressed {
                mix(theme::ROW_HI, BLACK, 0.25)
            } else if hover {
                theme::ROW_HI
            } else {
                mix(theme::BG, theme::TEXT, 0.06)
            };
            c.fill_round(x0, y0, x1, y1, radius, fill);
            let edge = if hover { mix(theme::BG, theme::PINK, 0.6) } else { theme::BORDER };
            c.stroke_round(x0, y0, x1, y1, radius, l.line, edge);
            if hover { theme::TEXT } else { theme::LABEL }
        }
    };
    if focus {
        let o = l.v(4);
        c.stroke_round(x0 - o, y0 - o, x1 + o, y1 + o, radius + o, (2 * l.line).max(2), theme::CYAN);
    }
    let f = menu::fit(c, text, l.font(size, BOLD), x1 - x0 - l.v(20));
    let tw = c.measure(text, f);
    let top = c.top_for((y0 + y1) / 2, f);
    c.put((x0 + x1 - tw) / 2, top, text, f, ink, 0);
}

/// `text` cut in the middle to be no wider than `width` (by `measure`):
/// a path keeps its drive and its last folders.
pub fn shorten_middle(text: &str, width: i32, mut measure: impl FnMut(&str) -> i32) -> String {
    if measure(text) <= width {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let cut = |keep: usize| {
        let head = keep / 3;
        let tail = keep - head;
        let mut s: String = chars[..head].iter().collect();
        s.push('\u{2026}');
        s.extend(&chars[chars.len() - tail..]);
        s
    };
    // The most characters kept that fit.
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if measure(&cut(mid)) <= width { lo = mid } else { hi = mid - 1 }
    }
    cut(lo)
}

/// A round mark: a tick for good, an exclamation mark else.
fn mark(c: &mut Canvas, l: &Layout, cx: i32, cy: i32, d: i32, m: Mark) {
    let col = match m {
        Mark::Good => theme::MINT,
        Mark::Warn => theme::AMBER,
        Mark::Bad => theme::CORAL,
    };
    c.dot(cx as f32, cy as f32, d as f32, col);
    if m == Mark::Good {
        // A tick of two strokes, as thin triangles' pairs.
        let (x, y, s) = (cx as f32, cy as f32, d as f32 / 22.0);
        let stroke = |c: &mut Canvas, a: (f32, f32), b: (f32, f32)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = (dx * dx + dy * dy).sqrt().max(0.001);
            let (nx, ny) = (-dy / len * 1.5 * s, dx / len * 1.5 * s);
            c.triangle([(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny)], theme::BG);
            c.triangle([(a.0 + nx, a.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)], theme::BG);
        };
        stroke(c, (x - 5.5 * s, y + 0.5 * s), (x - 1.5 * s, y + 4.5 * s));
        stroke(c, (x - 1.5 * s, y + 4.5 * s), (x + 6.0 * s, y - 4.5 * s));
    } else {
        let f = l.font((d * 100 / l.pct.max(1) as i32 * 7 / 10).max(8) as u32, BOLD);
        let tw = c.measure("!", f);
        let top = c.top_for(cy, f);
        c.put(cx - tw / 2, top, "!", f, theme::BG, 0);
    }
}

/// A card's ground with a stripe of `col` at its left.
fn card(c: &mut Canvas, l: &Layout, [x0, y0, x1, y1]: [i32; 4], col: Rgb, ground: f32) {
    c.fill_round(x0, y0, x1, y1, l.v(10), mix(theme::GRAPH_BG, col, ground));
    let inset = ((y1 - y0) / 4).min(l.v(14));
    c.fill_round(x0, y0 + inset, x0 + l.v(3), y1 - inset, l.v(2), col);
}

fn home(c: &mut Canvas, app: &App, pct: u32) {
    let (w, h) = (c.width, c.height);
    let l = Layout::new(w, h, pct);
    let home = layout(app, w, h, pct);
    c.clear(theme::BG);
    menu::glow(c, pct);
    header(c, &l, app);

    let look = |b: Button| {
        let (hover, pressed) = app.looks(Target::Button(b));
        (hover, pressed, app.keys && app.focused() == b && app.disabled(b).is_none())
    };
    let rect = |b: Button| home.buttons.iter().find(|(x, _)| *x == b).map(|(_, r)| *r);

    if let Some(r) = home.step {
        card(c, &l, r, theme::PINK, 0.0);
        let x = r[0] + l.v(26);
        let f = l.font(12, BOLD);
        let top = c.top_for(r[1] + l.v(28), f);
        c.put(x, top, "STEP 1", f, theme::PINK, 0);
        let f = l.font(24, BOLD);
        let top = c.top_for(r[1] + l.v(56), f);
        c.put(x, top, "CHOOSE YOUR GAME FOLDER", f, theme::TEXT, l.shadow);
        let (text, col) = match (&app.notice, &app.game) {
            (Some(Notice::NoGame), _) => {
                (format!("NO GAME FOUND IN THAT FOLDER. PICK THE FOLDER THAT HOLDS {GAME_EXE}"), theme::CORAL)
            }
            (_, Some(gone)) => (format!("THE GAME IS NO LONGER IN {}. CHOOSE ITS FOLDER AGAIN.", folder_of(gone)), theme::CORAL),
            _ => (format!("THE FOLDER THAT HOLDS {GAME_EXE}. STARROCK FINDS IT THERE."), theme::LABEL),
        };
        let weight = if col == theme::CORAL { SEMIBOLD } else { REGULAR };
        let f = menu::fit(c, &text, l.font(14, weight), r[2] - x - l.v(20));
        let top = c.top_for(r[1] + l.v(84), f);
        c.put(x, top, &text, f, col, 0);
        if let Some(b) = rect(Button::Choose) {
            button(c, &l, b, "CHOOSE GAME FOLDER", 16, Style::Main, app.disabled(Button::Choose).is_none(), look(Button::Choose));
            let f = l.font(12, SEMIBOLD);
            let top = c.top_for(r[1] + l.v(118), f);
            c.put(b[2] + l.v(24), top, "OR DRAG THE FOLDER ONTO THIS WINDOW,", f, theme::MUTED, 0);
        }
        if let Some(b) = rect(Button::ChooseFile) {
            let (hover, pressed, focus) = look(Button::ChooseFile);
            let f = l.font(12, BOLD);
            let text = "OR PICK THE GAME FILE INSTEAD";
            let mid = (b[1] + b[3]) / 2;
            let top = c.top_for(mid, f);
            let col = if pressed { theme::PINK } else if hover { theme::TEXT } else { theme::CYAN };
            c.put(b[0], top, text, f, col, 0);
            let tw = c.measure(text, f);
            c.fill_rect(b[0] as u32, (mid + l.v(9)) as u32, (b[0] + tw) as u32, (mid + l.v(9) + l.line) as u32, mix(theme::BG, col, 0.7));
            if focus {
                let o = l.v(5);
                c.stroke_round(b[0] - o, b[1] - l.v(2), b[0] + tw + o, b[3] + l.v(2), l.v(6), (2 * l.line).max(2), theme::CYAN);
            }
        }
    }
    if let (Some(r), Some(game)) = (home.game, app.game.as_ref()) {
        card(c, &l, r, theme::CYAN, 0.0);
        let x = r[0] + l.v(26);
        let f = l.font(11, BOLD);
        let top = c.top_for(r[1] + l.v(25), f);
        c.put(x, top, "GAME FOLDER", f, theme::CYAN, 0);
        let room = rect(Button::Choose).map_or(r[2], |b| b[0]) - x - l.v(24);
        let f = l.font(16, SEMIBOLD);
        let path = folder_of(game);
        let shown = shorten_middle(&path, room, |t| c.measure(t, f));
        let top = c.top_for(r[1] + l.v(52), f);
        c.put(x, top, &shown, f, theme::TEXT, 0);
        if let Some(b) = rect(Button::Choose) {
            button(c, &l, b, "CHANGE", 13, Style::Plain, app.disabled(Button::Choose).is_none(), look(Button::Choose));
        }
    }
    if let Some(r) = home.notice {
        let color = if matches!(app.notice, Some(Notice::ScanResult(true, _))) { theme::MINT } else { theme::CORAL };
        card(c, &l, r, color, 0.1);
        let x = r[0] + l.v(26);
        let (title, detail, hint) = match &app.notice {
            Some(Notice::Stopped(line)) => (
                "THE GAME STOPPED WITH AN ERROR",
                line.clone().unwrap_or_else(|| "THE LOG FILE HAS NOTHING TO SAY ABOUT IT.".to_owned()),
                "OPEN THE LOG FILE BELOW TO SEE ALL OF WHAT HAPPENED.",
            ),
            Some(Notice::SettingsError(why)) => ("MEMORY SAVER COULD NOT BE SAVED", why.clone(), ""),
            Some(Notice::ShaderError(why)) => ("SHADER FOLDER COULD NOT BE USED", why.clone(), "USE CHOOSE SHADERS TO TRY AGAIN."),
            Some(Notice::ScanResult(true, detail)) => ("PIPELINE SCAN COMPLETE", detail.clone(), ""),
            Some(Notice::ScanResult(false, detail)) => ("PIPELINE SCAN STOPPED", detail.clone(), "OPEN LOG FOR THE SCAN DETAILS."),
            Some(Notice::NotStarted(why)) => ("THE GAME DID NOT START", why.clone(), "CHECK THE PROBLEMS BELOW, OR START STARROCK AGAIN."),
            _ => ("", String::new(), ""),
        };
        let f = l.font(16, BOLD);
        let top = c.top_for(r[1] + l.v(22), f);
        c.put(x, top, title, f, color, 0);
        let f = l.font(13, REGULAR);
        let shown = shorten_end(c, &detail, f, r[2] - x - l.v(20));
        let top = c.top_for(r[1] + l.v(44), f);
        c.put(x, top, &shown, f, theme::TEXT, 0);
        let f = l.font(12, SEMIBOLD);
        let top = c.top_for(r[1] + l.v(63), f);
        c.put(x, top, hint, f, theme::MUTED, 0);
    }
    for &(i, r) in &home.problems {
        let check = &app.checks[i];
        let col = if check.mark == Mark::Bad { theme::CORAL } else { theme::AMBER };
        card(c, &l, r, col, 0.06);
        let tall = r[3] - r[1];
        let d = l.v(22);
        let x = r[0] + l.v(22) + d;
        mark(c, &l, r[0] + l.v(18) + d / 2, if tall >= l.v(50) { r[1] + l.v(21) } else { (r[1] + r[3]) / 2 }, d, check.mark);
        let tf = l.font(16, BOLD);
        let ff = l.font(13, REGULAR);
        if tall >= l.v(50) {
            let top = c.top_for(r[1] + l.v(21), tf);
            c.put(x, top, &check.problem, tf, col, 0);
            let f = menu::fit(c, &check.fix, ff, r[2] - x - l.v(16));
            let top = c.top_for(r[1] + l.v(43), f);
            c.put(x, top, &check.fix, f, theme::TEXT, 0);
        } else {
            // Little room: the problem and its fix on one line.
            let mid = (r[1] + r[3]) / 2;
            let tf = l.font(14, BOLD);
            let tw = c.measure(&check.problem, tf);
            let top = c.top_for(mid, tf);
            c.put(x, top, &check.problem, tf, col, 0);
            let fx = x + tw + l.v(14);
            let f = menu::fit(c, &check.fix, l.font(12, REGULAR), r[2] - fx - l.v(16));
            let shown = shorten_end(c, &check.fix, f, r[2] - fx - l.v(16));
            let top = c.top_for(mid, f);
            c.put(fx, top, &shown, f, theme::TEXT, 0);
        }
    }
    if let Some(mid) = home.passed {
        let mut x = l.v(30);
        let f = l.font(11, SEMIBOLD);
        for check in app.checks.iter().filter(|c| c.mark == Mark::Good) {
            let d = l.v(14);
            mark(c, &l, x + d / 2, mid, d, Mark::Good);
            let top = c.top_for(mid, f);
            c.put(x + d + l.v(7), top, check.name, f, theme::MUTED, 0);
            x += d + l.v(7) + c.measure(check.name, f) + l.v(22);
        }
    }

    // The line over the buttons: why the one pointed at does nothing, or
    // why LAUNCH does not, and the one-time wait.
    let pointed = app.hover.or(if app.keys { Some(Target::Button(app.focused())) } else { None });
    let why = match pointed {
        Some(Target::Button(b)) if b != Button::Launch => app.disabled(b),
        _ => None,
    };
    let f = l.font(12, SEMIBOLD);
    let top = c.top_for(home.line, f);
    let (left, col) = match why {
        Some(why) => (why, theme::AMBER),
        None if app.scanning => ("SCANNING PIPELINES. KEEP THE LAUNCHER OPEN.".to_owned(), theme::MINT),
        None if pointed == Some(Target::Button(Button::MemorySaver)) => ("RELEASE IDLE RAM SOONER. RESTORE AUTO IN SETTINGS.".to_owned(), theme::MUTED),
        None if pointed == Some(Target::Button(Button::Scan)) => ("OPTIONAL GPU TUNING AFTER PLAYING. THIS CAN TAKE A WHILE.".to_owned(), theme::MUTED),
        None => ("THE FIRST START PREPARES SHADERS ONCE. THAT TAKES A WHILE.".to_owned(), theme::MUTED),
    };
    c.put(l.v(30), top, &left, f, col, 0);
    if app.game_found().is_some() {
        let (text, col) = match app.launch_blocked() {
            Some(t) if app.running => (t, theme::MINT),
            Some(t) => (t, theme::CORAL),
            None => ("EVERYTHING IS READY".to_owned(), theme::MINT),
        };
        // Said only where it does not run into the line on the left.
        let tw = c.measure(&text, f);
        if l.v(30) + c.measure(&left, f) + l.v(24) <= l.w - l.v(30) - tw {
            c.put(l.w - l.v(30) - tw, top, &text, f, col, 0);
        }
    }

    if let Some(b) = rect(Button::Launch) {
        let (style, text) = if app.running { (Style::Running, "RUNNING") } else { (Style::Main, "LAUNCH") };
        button(c, &l, b, text, 26, style, app.disabled(Button::Launch).is_none() || app.running, look(Button::Launch));
    } else if let Some(b) = rect(Button::ChooseShaders) {
        button(c, &l, b, "CHOOSE SHADERS", 21, Style::Main, app.disabled(Button::ChooseShaders).is_none(), look(Button::ChooseShaders));
    } else if app.game_found().is_none() {
        // The second step, waiting for the first.
        let launch_mid = rect(Button::Settings).map_or(0, |r| (r[1] + r[3]) / 2);
        let f = l.font(14, BOLD);
        let text = "STEP 2: LAUNCH";
        let tw = c.measure(text, f);
        let top = c.top_for(launch_mid, f);
        c.put(l.w - l.v(30) - tw, top, text, f, mix(theme::BG, theme::MUTED, 0.6), 0);
    }
    if let Some(r) = rect(Button::MemorySaver) {
        let on = app.memory_saver.unwrap_or_else(starrock_gpu::memory_saver::automatic);
        let label = match (app.memory_saver.is_none(), on) {
            (true, true) => "MEMORY SAVER  AUTO (ON)",
            (true, false) => "MEMORY SAVER  AUTO (OFF)",
            (false, true) => "MEMORY SAVER  ON",
            (false, false) => "MEMORY SAVER  OFF",
        };
        let b = Button::MemorySaver;
        button(c, &l, r, label, 13, Style::Plain, app.disabled(b).is_none(), look(b));
    }
    let alert = matches!(app.notice, Some(Notice::Stopped(_)));
    for (b, text) in [(Button::Settings, "SETTINGS"), (Button::Log, "LOG"), (Button::Saves, "SAVES"), (Button::Scan, "SCAN PIPELINES")] {
        if let Some(r) = rect(b) {
            let style = if b == Button::Log && alert { Style::Alert } else { Style::Plain };
            button(c, &l, r, text, 13, style, app.disabled(b).is_none(), look(b));
        }
    }
    footer(c, &l, app);
    c.card((w, h), menu::radius(pct), l.line as u32, starrock_gpu::ui::s(3, pct).max(2));
}

/// The folder of the game's program, as shown.
fn folder_of(game: &std::path::Path) -> String {
    game.parent().unwrap_or(game).display().to_string()
}

/// `text` cut at its end to be no wider than `width` in `f`.
fn shorten_end(c: &mut Canvas, text: &str, f: starrock_gpu::ui::canvas::Font, width: i32) -> String {
    if c.measure(text, f) <= width {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let s: String = chars[..mid].iter().chain(['\u{2026}'].iter()).collect();
        if c.measure(&s, f) <= width { lo = mid } else { hi = mid - 1 }
    }
    chars[..lo].iter().chain(['\u{2026}'].iter()).collect()
}

/// Our name large, and on the right how things stand.
fn header(c: &mut Canvas, l: &Layout, app: &App) {
    let x = l.v(30);
    let f = l.font(12, BOLD);
    let top = c.top_for(l.v(30), f);
    c.put(x, top, "GAME LAUNCHER", f, theme::PINK, 0);
    let f = l.font(46, BOLD);
    let top = c.top_for(l.v(68), f);
    c.put(x, top, "STARROCK", f, theme::TEXT, l.shadow);
    c.fill_rect(0, l.v(104) as u32, l.w as u32, (l.v(104) + l.line) as u32, theme::DIVIDER);

    let problems = app.checks.iter().filter(|c| c.mark == Mark::Bad).count();
    let (text, col) = if app.running {
        ("THE GAME IS RUNNING".to_owned(), theme::MINT)
    } else if matches!(app.notice, Some(Notice::Stopped(_) | Notice::NotStarted(_))) {
        ("THE GAME STOPPED WITH AN ERROR".to_owned(), theme::CORAL)
    } else if app.game_found().is_none() {
        ("STEP 1 OF 2".to_owned(), theme::PINK)
    } else if problems == 1 {
        ("1 THING TO FIX".to_owned(), theme::CORAL)
    } else if problems > 1 {
        (format!("{problems} THINGS TO FIX"), theme::CORAL)
    } else {
        ("READY TO PLAY".to_owned(), theme::MINT)
    };
    let mid = l.v(40);
    let right = l.w - l.v(30);
    let x0 = menu::tag(c, l, right, mid, &text, col, true);
    c.dot((x0 - l.v(11)) as f32, mid as f32, l.v(8) as f32, col);
}

/// The keys along the bottom, as the menu's.
fn footer(c: &mut Canvas, l: &Layout, app: &App) {
    let h = l.h as u32;
    let r = menu::radius(l.pct);
    let ground = mix(theme::BG, BLACK, 0.42);
    for y in l.foot as u32..h {
        let i = starrock_gpu::ui::canvas::inset(y, h, r);
        c.fill_rect(i, y, l.w as u32 - i, y + 1, ground);
    }
    c.fill_rect(0, l.foot as u32, l.w as u32, (l.foot + l.line) as u32, theme::DIVIDER);
    let enter = match app.focused() {
        Button::Choose if app.game_found().is_none() => "CHOOSE GAME FOLDER",
        Button::Choose => "CHANGE GAME",
        Button::ChooseFile => "PICK THE GAME FILE",
        Button::Launch => "LAUNCH",
        Button::ChooseShaders => "CHOOSE SHADERS",
        Button::Scan => "SCAN PIPELINES",
        Button::MemorySaver => "TOGGLE MEMORY SAVER",
        Button::Settings => "SETTINGS",
        Button::Log => "OPEN LOG FILE",
        Button::Saves => "OPEN SAVES",
    };
    let mut hints: Vec<(&[Glyph], &str)> = vec![(&[Glyph::Left, Glyph::Right], "CHOOSE")];
    // Enter only where it does something.
    if app.disabled(app.focused()).is_none() {
        hints.push((&[Glyph::Key("ENTER")], enter));
    }
    let mid = l.foot + (l.h - l.foot) / 2;
    let words = l.font(11, SEMIBOLD);
    let mut x = l.v(26);
    for (glyphs, text) in hints {
        for &g in glyphs {
            x += menu::glyph(c, l, x, mid, g) + l.v(4);
        }
        let top = c.top_for(mid, words);
        c.put(x + l.v(2), top, text, words, theme::LABEL, 0);
        x += l.v(2) + c.measure(text, words) + l.v(20);
    }
    let f = l.font(11, SEMIBOLD);
    let text = "OR DRAG THE GAME FOLDER ONTO THIS WINDOW";
    let tw = c.measure(text, f);
    let top = c.top_for(mid, f);
    let credit_x = menu::shader_credit(c, l, x);
    if app.game_found().is_some() && !app.running && x + tw + l.v(18) <= credit_x {
        c.put(x, top, text, f, mix(theme::BG, theme::MUTED, 0.75), 0);
    }
}

/// Over the settings menu: the BACK button, and what the mouse points at
/// or presses.
fn settings_marks(c: &mut Canvas, app: &App, view: &menu::View, pct: u32) {
    let l = Layout::new(c.width, c.height, pct);
    let spots = menu::spots(view, c.width, c.height, pct);
    for (spot, r) in spots {
        let t = Target::Menu(spot);
        let (hover, pressed) = app.looks(t);
        match spot {
            Spot::Back => {
                button(c, &l, r, "", 13, Style::Plain, true, (hover, pressed, false));
                // An arrow and the word, together in the middle.
                let f = l.font(13, BOLD);
                let tw = c.measure("BACK", f);
                let gap = l.v(10);
                let x = (r[0] + r[2] - tw - gap) / 2 + l.v(3);
                let mid = (r[1] + r[3]) / 2 + if pressed { l.line } else { 0 };
                let ink = if hover { theme::TEXT } else { theme::LABEL };
                menu::arrow(c, x, mid, l.v(5), -1, if hover { theme::PINK } else { theme::CYAN });
                let top = c.top_for(mid, f);
                c.put(x + gap, top, "BACK", f, ink, 0);
            }
            Spot::Tab(k) if (hover || pressed) && k != view.tab => {
                let col = mix(theme::BG, theme::PINK, if pressed { 0.8 } else { 0.45 });
                c.stroke_round(r[0], r[1], r[2], r[3], l.v(8), l.line, col);
            }
            Spot::Less(_) | Spot::More(_) if hover || pressed => {
                let cx = (r[0] + r[2]) / 2;
                let cy = (r[1] + r[3]) / 2;
                let rad = l.v(12);
                if pressed {
                    c.dot(cx as f32, cy as f32, (2 * rad) as f32, mix(theme::BG, theme::PINK, 0.35));
                } else {
                    c.stroke_round(cx - rad, cy - rad, cx + rad, cy + rad, rad, l.line, mix(theme::BG, theme::PINK, 0.7));
                }
                let dir = if matches!(spot, Spot::Less(_)) { -1 } else { 1 };
                menu::arrow(c, cx, cy, l.v(5), dir, if pressed { theme::TEXT } else { theme::PINK });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_path_is_cut_in_the_middle() {
        let by_chars = |t: &str| t.chars().count() as i32;
        let path = r"C:\Users\Someone\Games\A Very Long Folder Name\game";
        assert_eq!(shorten_middle(path, 100, by_chars), path);
        let short = shorten_middle(path, 20, by_chars);
        assert_eq!(short.chars().count(), 20);
        assert!(short.starts_with(r"C:\Use") && short.ends_with(r"Name\game") && short.contains('\u{2026}'));
        assert_eq!(shorten_middle(path, 1, by_chars), "\u{2026}");
    }
}
