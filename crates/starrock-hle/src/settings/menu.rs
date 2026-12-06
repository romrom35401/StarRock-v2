//! The settings menu over the game: opened and closed with F1, driven by a
//! pad's d-pad or left stick, B and the shoulders, or by the keyboard's
//! arrows, Escape and Q and E (`crate::modules::gameinput` gives the
//! buttons held at each of its polls). Up and down choose an option, left
//! and right step its value through the game's own and its choices; each
//! change is saved to the file at once and given to the game as its option
//! takes it. While the menu is open, and until everything is let go after
//! it closes, the game is given no pad or keyboard input. Drawn by
//! `starrock_gpu::ui` from a [`View`] made here.
//!
//! The launcher (`apps/starrock`) shows the same menu over the same file
//! with the game not running ([`Offline`]).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use starrock_game::settings::{Page, Target, When};
use starrock_gpu::ui::menu::{self as ui, ROWS, Shade, Tag, View};

use super::{Opt, Pick, QUEUED, State, save, state};

/// The menu's actions, as bits of what is held.
pub const UP: u32 = 1;
pub const DOWN: u32 = 2;
pub const LEFT: u32 = 4;
pub const RIGHT: u32 = 8;
pub const CONFIRM: u32 = 0x10;
pub const BACK: u32 = 0x20;
pub const PREV_PAGE: u32 = 0x40;
pub const NEXT_PAGE: u32 = 0x80;
pub const TOGGLE: u32 = 0x100;

const DIRECTIONS: u32 = UP | DOWN | LEFT | RIGHT;
/// A direction held repeats after this, then this often.
const REPEAT_AFTER: Duration = Duration::from_millis(350);
const REPEAT_EVERY: Duration = Duration::from_millis(90);

/// The tabs: the page each shows, its name and what it holds.
const TABS: [(Page, &str, &str); 5] = [
    (Page::Display, "DISPLAY", "THE PICTURE'S SIZE, FRAME RATE AND GAMMA"),
    (Page::Picture, "PICTURE", "UPSCALING, SHARPENING, ANTI-ALIASING, MOTION BLUR AND TEXTURES"),
    (Page::Frames, "FRAMES", "FRAME GENERATION AND NVIDIA REFLEX"),
    (Page::RayTracing, "RAY TRACING", "THE GAME'S RAY TRACING. NOT ALL OF IT IS TESTED."),
    (
        Page::GameQuality,
        "GAME QUALITY",
        "THE GAME'S OWN QUALITY SETTINGS. NOT ALL OF THEM ARE TESTED.",
    ),
];

#[derive(Default)]
pub(super) struct Menu {
    open: bool,
    page: usize,
    /// Per tab: the option chosen and the first one shown.
    cursor: [usize; TABS.len()],
    top: [usize; TABS.len()],
    /// What was held at the last poll.
    held: u32,
    /// The direction repeating and when it repeats next.
    repeat: Option<(u32, Instant)>,
    /// Closed, and the game gets nothing until all is let go.
    swallow: bool,
    /// A line for the note until the next action (a change not saved).
    note: Option<String>,
    /// A pad gave the last press: its buttons in the hints.
    pad: bool,
}

/// The options of tab `tab`, by index into the state's.
fn on_tab(s: &State, tab: usize) -> Vec<usize> {
    (0..s.opts.len()).filter(|&i| s.opts[i].def.page == TABS[tab].0).collect()
}

/// Where `pick` stands in an option's values: the game's own first.
fn index(pick: Pick) -> usize {
    pick.map_or(0, |i| i + 1)
}

fn pick(index: usize) -> Pick {
    index.checked_sub(1)
}

fn fg_limit(s: &State) -> Option<u32> {
    let [dlss, fsr] = match s.fg_limits {
        Some(limits) => limits,
        None if s.offline => return None,
        None => [0, 0],
    };
    let generator = s.opts.iter().find(|o| o.def.target == Target::FrameGenerator)?;
    let selected = generator.env.as_ref().map(|e| e.1)
        .or_else(|| generator.wanted.map(|i| generator.def.choices[i].value));
    Some(match selected.map(|v| v as u32) {
        Some(1) => dlss,
        Some(2) => fsr,
        _ if dlss > 0 => dlss,
        _ => fsr,
    })
}

fn choice_count(s: &State, o: &Opt) -> usize {
    if o.def.target == Target::FrameGeneration && let Some(max) = fg_limit(s) {
        return o.def.choices.iter().take_while(|c| c.value <= f64::from(max)).count();
    }
    o.def.choices.len()
}

/// When a change of `o` takes effect: at the next start for every option
/// with the game not running (the launcher's).
fn when(s: &State, o: &Opt) -> When {
    if s.offline { When::Start("the game is not running") } else { o.when(s.live) }
}

/// The menu's share of a poll of the input: the actions held now on the
/// keyboard and on the pads, and whether anything at all is pressed. True
/// if the game is to get no input from this poll.
pub fn input(keys: u32, pad: u32, anything: bool) -> bool {
    let mut guard = state();
    let Some(s) = guard.as_mut() else {
        return false;
    };
    let held = keys | pad;
    let pressed = held & !s.menu.held;
    // Streamline can learn a different maximum once frames start presenting.
    s.refresh_fg_limits();
    s.menu.held = held;
    if pressed & pad != 0 {
        s.menu.pad = true;
    } else if pressed & keys != 0 {
        s.menu.pad = false;
    }
    if pressed & TOGGLE != 0 {
        if s.menu.open {
            close(s);
        } else {
            s.menu.open = true;
            s.menu.swallow = false;
            show(s);
        }
        return true;
    }
    if !s.menu.open {
        if s.menu.swallow && anything {
            return true;
        }
        s.menu.swallow = false;
        return false;
    }
    let now = Instant::now();
    let mut act = pressed;
    match s.menu.repeat {
        _ if pressed & DIRECTIONS != 0 => {
            let d = pressed & DIRECTIONS;
            s.menu.repeat = Some((d & d.wrapping_neg(), now + REPEAT_AFTER));
        }
        Some((d, _)) if held & d == 0 => s.menu.repeat = None,
        Some((d, at)) if now >= at => {
            act |= d;
            s.menu.repeat = Some((d, now + REPEAT_EVERY));
        }
        _ => {}
    }
    if act != 0 {
        act_on(s, act);
    }
    // Every poll while open: how an option stands can change by itself.
    if s.menu.open {
        show(s);
    }
    true
}

fn close(s: &mut State) {
    s.menu.open = false;
    s.menu.repeat = None;
    s.menu.note = None;
    s.menu.swallow = true;
    starrock_gpu::ui::hide_menu();
}

fn act_on(s: &mut State, act: u32) {
    let tab = s.menu.page;
    let list = on_tab(s, tab);
    let at = s.menu.cursor[tab].min(list.len().saturating_sub(1));
    s.menu.note = None;
    if act & BACK != 0 {
        close(s);
        return;
    }
    if act & (PREV_PAGE | NEXT_PAGE) != 0 {
        let step = if act & PREV_PAGE != 0 { TABS.len() - 1 } else { 1 };
        s.menu.page = (tab + step) % TABS.len();
        return;
    }
    let Some(&o) = list.get(at) else { return };
    if act & UP != 0 {
        s.menu.cursor[tab] = (at + list.len() - 1) % list.len();
    } else if act & DOWN != 0 {
        s.menu.cursor[tab] = (at + 1) % list.len();
    } else if act & (LEFT | RIGHT | CONFIRM) != 0 && s.opts[o].env.is_none() {
        // One step through the game's own and the choices, round.
        let n = choice_count(s, &s.opts[o]) + 1;
        let step = if act & LEFT != 0 { n - 1 } else { 1 };
        let current = index(s.opts[o].wanted).min(n - 1);
        let _ = change(s, o, pick((current + step) % n));
    }
    // The chosen row stays in view.
    let at = s.menu.cursor[tab];
    let top = &mut s.menu.top[tab];
    if at < *top {
        *top = at;
    } else if at >= *top + ROWS {
        *top = at + 1 - ROWS;
    }
}

/// The file's value of option `o` becomes `to`: written to the file at
/// once, and given to the game at once or at the next start.
fn change(s: &mut State, o: usize, to: Pick) -> std::io::Result<()> {
    let opt = &mut s.opts[o];
    if opt.wanted == to {
        return Ok(());
    }
    let (was, def) = (opt.text(opt.wanted), opt.def);
    opt.wanted = to;
    let text = to.map_or("default", |i| def.choices[i].text);
    s.file.set(def.key, text, def.page);
    let result = save(&s.path, &s.file.text());
    let saved = match &result {
        Ok(()) => format!("written to {}", s.path.display()),
        Err(e) => {
            s.menu.note = Some(format!("NOT SAVED: {}", e.to_string().to_uppercase()));
            format!("not written to {} ({e})", s.path.display())
        }
    };
    let value = to.map(|i| def.choices[i].value);
    let applies = when(s, &s.opts[o]);
    let opt = &mut s.opts[o];
    let when = match applies {
        w @ (When::Now | When::Reset) if !def.target.in_block() => {
            opt.running = to;
            super::ours(def.target, value);
            if w == When::Now {
                "at once, by the layer".to_owned()
            } else {
                "at the title's frame reset, which the layer asks for".to_owned()
            }
        }
        w @ (When::Now | When::Reset) => {
            opt.queued = Some(to);
            QUEUED.store(true, std::sync::atomic::Ordering::Release);
            let how =
                if w == When::Now { "at once" } else { "at once, by the title's frame reset" };
            how.to_owned()
        }
        When::Start(why) => format!("at the next start ({why})"),
    };
    println!("settings       menu: {} {} -> {}, {when}; {saved}", def.key, was, opt.text(to));
    if s.offline && def.target == Target::MfgUnlocker {
        s.read_fg_limits();
    }
    result
}

/// Words for the player in place of the code's: the game, and no name for
/// the layer.
fn plain(text: &str) -> String {
    [
        ("not the layer's", "not ours"),
        ("the layer's", "our"),
        ("The layer's", "Our"),
        ("the title's", "the game's"),
        ("The title's", "The game's"),
        ("the title", "the game"),
        ("The title", "The game"),
    ]
    .iter()
    .fold(text.to_owned(), |t, (from, to)| t.replace(from, to))
    .to_uppercase()
}

/// How a value is shown: the environment's where it fixes the option.
fn value(o: &Opt, count: usize) -> (String, Shade, Option<usize>) {
    let at = match &o.env {
        Some((_, v)) => match o.def.choices.iter().position(|c| (c.value - v).abs() < 1e-4) {
            Some(i) => Some(i),
            None => return (o.number(*v).to_uppercase(), Shade::Set, None),
        },
        None => o.wanted,
    };
    match at {
        None if o.def.target == Target::MemorySaver => {
            let state = if starrock_gpu::memory_saver::automatic() { "ON" } else { "OFF" };
            (format!("AUTO ({state})"), Shade::Default, Some(0))
        }
        Some(i) => {
            let i = i.min(count.saturating_sub(1));
            let text = o.def.choices[i].text;
            let shade = match text {
                "off" => Shade::Off,
                "on" => Shade::On,
                _ => Shade::Set,
            };
            (text.to_uppercase(), shade, Some(i + 1))
        }
        None => {
            let own = match (
                o.def.target.layer_default(),
                super::field_default(o.def.key),
                o.title,
            ) {
                (Some(ours), _, _) => format!("DEFAULT ({})", ours.to_uppercase()),
                (None, Some(v), _) => format!("DEFAULT ({})", o.number(v).to_uppercase()),
                (None, None, Some(v)) => format!("DEFAULT ({})", o.number(v).to_uppercase()),
                (None, None, None) => "DEFAULT".to_owned(),
            };
            (own, Shade::Default, Some(0))
        }
    }
}

/// A change of option `o` waits for the game to start again; with the game
/// not running, every change does, and none is told apart.
fn waiting(s: &State, o: &Opt) -> bool {
    !s.offline && o.env.is_none() && matches!(when(s, o), When::Start(_)) && o.wanted != o.running
}

/// The note under what the chosen option does, and whether it asks to be
/// seen.
fn note(s: &State, o: &Opt) -> (String, bool) {
    if let Some(note) = &s.menu.note {
        return (note.clone(), true);
    }
    if let (Some((text, _)), Some(var)) = (&o.env, o.def.env) {
        let text = text.to_uppercase();
        return (format!("FIXED BY {var}={text} AT THE START: IT CANNOT BE CHANGED HERE"), true);
    }
    if s.offline {
        if o.def.target == Target::FrameGeneration {
            let text = if s.fg_limits.is_some() {
                "AVAILABLE LEVELS FROM THE LAST GAME RUN"
            } else {
                "REQUESTED LEVEL. HARDWARE SUPPORT IS CHECKED WHEN THE GAME STARTS"
            };
            return (text.to_owned(), false);
        }
        return ("SAVED AS YOU CHANGE IT. APPLIES WHEN THE GAME STARTS".to_owned(), false);
    }
    if s.manager.is_none() && o.def.target.in_block() {
        let why = "NO HOOKS FOR THIS BUILD OF THE GAME: ITS SETTINGS ARE NOT CHANGED";
        return (why.to_owned(), true);
    }
    let when = match when(s, o) {
        When::Start(_) if waiting(s, o) => {
            return ("CHANGED: APPLIES WHEN THE GAME STARTS AGAIN".to_owned(), true);
        }
        When::Start(_) if o.def.target == Target::MfgUnlocker => {
            return (super::ours_status(o.def.target).to_uppercase(), false);
        }
        When::Start(_) => {
            return ("SAVED AS YOU CHANGE IT. APPLIES WHEN THE GAME STARTS AGAIN".to_owned(), false);
        }
        When::Now => "SAVED AS YOU CHANGE IT. APPLIES AT ONCE",
        When::Reset => {
            "SAVED AS YOU CHANGE IT. APPLIES AT ONCE; THE GAME REMAKES ITS PICTURE'S RESOURCES"
        }
    };
    let status = plain(super::ours_status(o.def.target).trim());
    if status.is_empty() { (when.to_owned(), false) } else { (format!("{when}. {status}"), false) }
}

/// What the menu shows as it stands.
fn view(s: &State) -> View {
    let tab = s.menu.page;
    let list = on_tab(s, tab);
    let at = s.menu.cursor[tab].min(list.len().saturating_sub(1));
    let tabs = (0..TABS.len())
        .map(|t| ui::Tab {
            name: TABS[t].1.to_owned(),
            waiting: on_tab(s, t).iter().any(|&o| waiting(s, &s.opts[o])),
        })
        .collect();
    let rows = list
        .iter()
        .map(|&i| {
            let o = &s.opts[i];
            let count = choice_count(s, o);
            let (value, shade, chosen) = value(o, count);
            let tag = if o.env.is_some() {
                Tag::Fixed
            } else if waiting(s, o) {
                Tag::Changed
            } else if !s.offline && matches!(when(s, o), When::Start(_)) {
                Tag::Restart
            } else {
                Tag::None
            };
            ui::Row {
                label: o.def.label.to_uppercase(),
                value,
                shade,
                choices: count + 1,
                chosen,
                tag,
            }
        })
        .collect();
    let (about, (note, warn)) = match list.get(at) {
        Some(&o) => (plain(s.opts[o].def.about), note(s, &s.opts[o])),
        None => (String::new(), (String::new(), false)),
    };
    View {
        tabs,
        tab,
        blurb: TABS[tab].2.to_owned(),
        rows,
        at,
        top: s.menu.top[tab],
        restarts: s.opts.iter().filter(|o| waiting(s, o)).count(),
        about,
        note,
        warn,
        pad: s.menu.pad,
        launcher: s.offline,
    }
}

/// The menu as it stands, shown from the next present.
fn show(s: &State) {
    starrock_gpu::ui::show_menu(view(s));
}

/// The menu without the game: the launcher's settings screen, over the
/// file the game reads at its start, with the menu's tabs, rows, steps and
/// saving. With the game not running every change applies at its next
/// start: the note says so once, and no row is tagged with it.
pub struct Offline(State);

impl Offline {
    /// The settings file at `path` (the game's defaults while there is
    /// none), its folder made for the first change to be saved in.
    pub fn open(path: PathBuf) -> Offline {
        let text = std::fs::read_to_string(&path).unwrap_or_else(|_| super::file::default_text());
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let (file, mut opts) = super::parse_file(&path, &text);
        for o in &mut opts {
            o.running = o.wanted;
        }
        let mut state = State {
            path,
            file,
            opts,
            menu: Menu::default(),
            manager: None,
            live: false,
            applied: false,
            offline: true,
            fg_limits: None,
        };
        state.read_fg_limits();
        Offline(state)
    }

    fn memory_saver_index(&self) -> usize {
        self.0.opts.iter().position(|o| o.def.target == Target::MemorySaver)
            .expect("Memory Saver is in SETTINGS")
    }

    pub fn memory_saver(&self) -> Option<bool> {
        let opt = &self.0.opts[self.memory_saver_index()];
        opt.wanted.map(|i| opt.def.choices[i].value != 0.0)
    }

    pub fn set_memory_saver(&mut self, on: bool) -> std::io::Result<()> {
        let o = self.memory_saver_index();
        let choice = self.0.opts[o].def.choices.iter().position(|c| c.value == u8::from(on) as f64)
            .expect("Memory Saver has both switch values");
        change(&mut self.0, o, Some(choice))
    }

    /// What the menu shows.
    pub fn view(&self) -> View {
        view(&self.0)
    }

    /// The menu's actions ([`UP`] to [`NEXT_PAGE`]) as one press; [`BACK`]
    /// and [`TOGGLE`] are the launcher's own.
    pub fn act(&mut self, act: u32) {
        let act = act & !(BACK | TOGGLE);
        if act != 0 {
            act_on(&mut self.0, act);
        }
    }

    /// Tab `tab` shown.
    pub fn show_tab(&mut self, tab: usize) {
        if tab < TABS.len() {
            self.0.menu.page = tab;
            self.0.menu.note = None;
        }
    }

    /// Row `row` of the tab shown chosen.
    pub fn choose(&mut self, row: usize) {
        let tab = self.0.menu.page;
        if row < on_tab(&self.0, tab).len() && self.0.menu.cursor[tab] != row {
            self.0.menu.cursor[tab] = row;
            self.0.menu.note = None;
        }
    }

    /// The list moved by `rows` (down when positive), the chosen row kept
    /// among those shown.
    pub fn scroll(&mut self, rows: isize) {
        let s = &mut self.0;
        let tab = s.menu.page;
        let total = on_tab(s, tab).len();
        let top = ui::first_shown(s.menu.top[tab], s.menu.cursor[tab], total);
        let top = top.saturating_add_signed(rows).min(total.saturating_sub(ROWS));
        s.menu.top[tab] = top;
        let last = (top + ROWS).min(total).saturating_sub(1);
        s.menu.cursor[tab] = s.menu.cursor[tab].clamp(top, last.max(top));
    }
}

#[cfg(test)]
mod tests {
    use super::super::{FRAME_RATE, file, options, parse};
    use super::*;
    use starrock_game::settings::{RETIRED, SETTINGS, Target};

    fn blank(path: std::path::PathBuf) -> State {
        State {
            path,
            file: file::File::parse(""),
            opts: options(),
            menu: Menu::default(),
            manager: None,
            live: false,
            applied: false,
            offline: false,
            fg_limits: None,
        }
    }

    fn key_at(s: &State, key: &str) -> usize {
        s.opts.iter().position(|o| o.def.key == key).unwrap()
    }

    #[test]
    fn mfg_unlocker_has_separate_limits_and_keeps_the_saved_multiplier() {
        let dir = std::env::temp_dir().join(format!("starrock-mfg-menu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.ini");
        std::fs::write(&path, "[frames]\nframe_generator = dlss\nframe_generation = 4x\n").unwrap();
        std::fs::write(dir.join("frame-generation-limits.txt"), concat!(env!("CARGO_PKG_VERSION"), " 1 0\n")).unwrap();
        let mut menu = Offline::open(path.clone());
        assert_eq!(fg_limit(&menu.0), Some(1));
        let unlock = key_at(&menu.0, "mfg_unlocker");
        change(&mut menu.0, unlock, Some(1)).unwrap();
        assert_eq!(fg_limit(&menu.0), None);
        let fg = key_at(&menu.0, "frame_generation");
        assert_eq!(menu.0.opts[fg].def.choices.last().unwrap().text, "6x");
        assert!(std::fs::read_to_string(&path).unwrap().contains("frame_generation = 4x"));
        std::fs::write(dir.join("frame-generation-limits-mfg.txt"), concat!(env!("CARGO_PKG_VERSION"), " 5 1\n")).unwrap();
        assert_eq!(fg_limit(&Offline::open(path).0), Some(5));
        change(&mut menu.0, unlock, Some(0)).unwrap();
        assert_eq!(fg_limit(&menu.0), Some(1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn launcher_saves_fullscreen_for_the_next_start() {
        let path = std::env::temp_dir().join(format!("starrock-fullscreen-{}.ini", std::process::id()));
        let mut menu = Offline::open(path.clone());
        let row = menu.view().rows.iter().position(|row| row.label == "FULLSCREEN").unwrap();
        let option = key_at(&menu.0, "fullscreen");
        assert_eq!(menu.0.opts[option].def.when, When::Now);
        menu.choose(row);
        menu.act(LEFT);
        assert!(std::fs::read_to_string(&path).unwrap().contains("fullscreen = on"));
        assert_eq!(Offline::open(path.clone()).view().rows[row].value, "ON");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn frame_generation_shows_and_cycles_only_levels_the_generator_supports() {
        let dir = std::env::temp_dir().join(format!("starrock-menu-fg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.ini");
        std::fs::write(&path, "[frames]\nframe_generation = 4x\nframe_generator = dlss\n").unwrap();
        // A release which shipped without Streamline recorded zero even on supported cards.
        std::fs::write(dir.join("frame-generation-limits.txt"), "0 0\n").unwrap();
        assert_eq!(fg_limit(&Offline::open(path.clone()).0), None);
        std::fs::write(dir.join("frame-generation-limits.txt"), concat!(env!("CARGO_PKG_VERSION"), " 1 0\n")).unwrap();
        let mut menu = Offline::open(path.clone());
        let tab = TABS.iter().position(|t| t.0 == Page::Frames).unwrap();
        menu.show_tab(tab);
        let row = menu.view().rows.iter().position(|r| r.label == "FRAME GENERATION").unwrap();
        menu.choose(row);
        let v = menu.view();
        assert_eq!((v.rows[row].value.as_str(), v.rows[row].choices, v.rows[row].chosen), ("2X", 3, Some(2)));
        menu.act(RIGHT);
        assert_eq!(menu.view().rows[row].chosen, Some(0));
        menu.act(LEFT);
        assert!(std::fs::read_to_string(&path).unwrap().contains("frame_generation = 2x"));
        let generator = key_at(&menu.0, "frame_generator");
        change(&mut menu.0, generator, Some(1)).unwrap();
        assert_eq!(menu.view().rows[row].value, "OFF");
        assert_eq!(menu.view().rows[row].choices, 2);
        menu.0.fg_limits = Some([3, 1]);
        change(&mut menu.0, generator, Some(0)).unwrap();
        assert_eq!(menu.view().rows[row].choices, 5);
        menu.act(RIGHT);
        menu.act(RIGHT);
        assert_eq!(menu.view().rows[row].value, "4X");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The real view of every tab: each option of the table on exactly one
    /// tab, as a row of it, and no retired key on any.
    #[test]
    fn every_option_is_on_exactly_one_tab() {
        let mut s = blank(std::env::temp_dir().join("starrock-menu-test-unused.ini"));
        s.fg_limits = Some([5, 1]);
        let mut seen = vec![0; s.opts.len()];
        for tab in 0..TABS.len() {
            s.menu.page = tab;
            let v = view(&s);
            let list = on_tab(&s, tab);
            assert!(!list.is_empty(), "{} is empty", TABS[tab].1);
            assert_eq!(v.rows.len(), list.len());
            assert_eq!(v.tabs.len(), TABS.len());
            assert_eq!(v.tabs[tab].name, TABS[tab].1);
            for (row, &o) in v.rows.iter().zip(&list) {
                seen[o] += 1;
                assert_eq!(row.label, s.opts[o].def.label.to_uppercase());
                assert_eq!(row.choices, s.opts[o].def.choices.len() + 1);
                assert!(!row.value.is_empty());
                assert!(!RETIRED.contains(&s.opts[o].def.key));
            }
            assert!(!v.about.is_empty() && v.about == v.about.to_uppercase());
        }
        for (o, n) in seen.iter().enumerate() {
            assert_eq!(*n, 1, "{}", s.opts[o].def.key);
        }
        assert_eq!(seen.len(), SETTINGS.len());
        // The tabs as asked for: the first rows of each.
        let first = |tab: usize| s.opts[on_tab(&s, tab)[0]].def.key;
        assert_eq!(
            [first(0), first(1), first(2), first(3)],
            ["resolution", "upscaler", "frame_generation", "ray_tracing"]
        );
        assert_eq!(s.opts[key_at(&s, "ray_tracing")].def.target, Target::RayTracing);
    }

    /// Right steps through the game's own and every choice, round; left
    /// goes back; each step is in the file at once. A change of the next
    /// start's waits, counted in the header, until it is undone.
    #[test]
    fn steps_go_round_and_are_saved() {
        let name = format!("starrock-menu-test-{}.ini", std::process::id());
        let path = std::env::temp_dir().join(name);
        let mut s = blank(path.clone());
        let res = key_at(&s, "resolution");
        if s.opts[res].env.is_some() {
            return;
        }
        s.menu.page = 0;
        s.menu.cursor[0] = on_tab(&s, 0).iter().position(|&o| o == res).unwrap();
        let n = s.opts[res].def.choices.len() + 1;
        for k in 1..=n {
            act_on(&mut s, RIGHT);
            assert_eq!(s.opts[res].wanted, pick(k % n));
        }
        act_on(&mut s, RIGHT);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("resolution = 3840x2160"), "{text}");
        let v = view(&s);
        assert_eq!(v.restarts, 1);
        assert_eq!(v.rows[s.menu.cursor[0]].tag, Tag::Changed);
        assert!(v.tabs[0].waiting && v.warn);
        act_on(&mut s, LEFT);
        assert_eq!(s.opts[res].wanted, None);
        assert_eq!(view(&s).restarts, 0);
        assert!(std::fs::read_to_string(&path).unwrap().contains("resolution = default"));
        let _ = std::fs::remove_file(&path);
    }

    /// Down and up wrap, the list keeps the chosen row in view, and the tab
    /// keys go round the tabs.
    #[test]
    fn rows_and_tabs_go_round() {
        let mut s = blank(std::env::temp_dir().join("starrock-menu-test-unused.ini"));
        act_on(&mut s, PREV_PAGE);
        assert_eq!(s.menu.page, TABS.len() - 1);
        let rows = on_tab(&s, s.menu.page).len();
        assert!(rows > ROWS);
        act_on(&mut s, UP);
        assert_eq!(s.menu.cursor[s.menu.page], rows - 1);
        assert_eq!(s.menu.top[s.menu.page], rows - ROWS);
        act_on(&mut s, DOWN);
        assert_eq!((s.menu.cursor[s.menu.page], s.menu.top[s.menu.page]), (0, 0));
        act_on(&mut s, NEXT_PAGE);
        assert_eq!(s.menu.page, 0);
    }

    /// The frame rate's new choices parse from the file, `unlimited` by its
    /// text and its number, and go back to the file as written.
    #[test]
    fn frame_rates_round_trip() {
        let s = blank(std::env::temp_dir().join("starrock-menu-test-unused.ini"));
        let def = s.opts[key_at(&s, FRAME_RATE)].def;
        for (text, value) in [("90", 90.0), ("120", 120.0), ("144", 144.0), ("unlimited", 1000.0)] {
            let Some(Some(i)) = parse(def, text) else { panic!("{text}") };
            assert_eq!(def.choices[i].value, value);
            let mut f = file::File::parse("[display]\nframe_rate = 60\n");
            f.set(FRAME_RATE, def.choices[i].text, def.page);
            let again = file::File::parse(&f.text());
            let e = again.entries().find(|e| e.key == FRAME_RATE).unwrap();
            assert_eq!(parse(def, e.value), Some(Some(i)));
        }
        assert_eq!(parse(def, "UNLIMITED"), parse(def, "1000"));
        let rt = s.opts[key_at(&s, "ray_tracing")].def;
        assert_eq!(rt.page, Page::RayTracing);
        assert!(matches!(rt.when, When::Start(_)));
        assert_eq!(parse(rt, "off"), Some(Some(0)));
    }

    /// The launcher's menu: the same rows, no tag of a restart, a change
    /// saved at once (its folder made) and no engine state touched.
    #[test]
    fn offline_changes_are_the_next_starts() {
        let dir = std::env::temp_dir().join(format!("starrock-offline-test-{}", std::process::id()));
        let path = dir.join("0000ABCD").join("settings.ini");
        let mut m = Offline::open(path.clone());
        let v = m.view();
        assert!(v.launcher && v.restarts == 0 && !v.warn);
        assert_eq!(v.rows.len(), on_tab(&m.0, 0).len());
        assert!(v.rows.iter().all(|r| matches!(r.tag, Tag::None | Tag::Fixed)));
        assert_eq!(v.note, "SAVED AS YOU CHANGE IT. APPLIES WHEN THE GAME STARTS");
        let res = key_at(&m.0, "resolution");
        if m.0.opts[res].env.is_none() {
            assert_eq!(m.0.opts[res].wanted, Some(1)); // 2560x1440 on first run.
            m.choose(on_tab(&m.0, 0).iter().position(|&o| o == res).unwrap());
            m.act(RIGHT | BACK);
            assert_eq!(m.0.opts[res].wanted, Some(2));
            assert_eq!(m.0.opts[res].running, Some(1));
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(text.contains("resolution = 1920x1080"), "{text}");
            assert_eq!(m.view().restarts, 0);
            // Read again as the game would.
            let again = Offline::open(path.clone());
            assert_eq!(again.0.opts[res].wanted, Some(2));
        }
        m.show_tab(TABS.len() - 1);
        let rows = on_tab(&m.0, TABS.len() - 1).len();
        m.scroll(100);
        let v = m.view();
        assert_eq!(v.top, rows - ROWS);
        assert_eq!(v.at, rows - ROWS);
        m.scroll(-1);
        assert_eq!((m.view().top, m.view().at), (rows - ROWS - 1, rows - ROWS));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_words_name_the_game() {
        let said = plain("Needs the layer's upscaler (DLSS or FSR) on.");
        assert_eq!(said, "NEEDS OUR UPSCALER (DLSS OR FSR) ON.");
        let said = plain("Waits for the title's frame reset.");
        assert_eq!(said, "WAITS FOR THE GAME'S FRAME RESET.");
    }
}
