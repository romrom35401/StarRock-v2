//! The frame-rate counter in the top left corner (F3; on from the start
//! unless `STARROCK_FPS_COUNTER=0`): frames a second as one large figure
//! coloured by how near it is to 60, the time a frame takes, the rate of
//! the slowest frames of the last seconds, the processor's and the card's
//! part of a frame, and a graph of the frame times with a line at 60. A
//! row of chips under the graph says how the picture is made: the scene's
//! height and the output's, the upscaler, frame generation and ray tracing.
//!
//! The times are the game's frames at the host's present ([`frame`]). The
//! card is made anew four times a second and drawn again only when what it
//! shows changed, so the counter costs a few text draws on the processor a
//! quarter second and a handful of small copies a frame.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

use super::canvas::{Canvas, Rgb, mix, theme};
use super::s;

/// How often the card is made anew.
const EVERY: Duration = Duration::from_millis(250);
/// Frame times kept: the graph and the slowest frames are of these.
const KEPT: usize = 360;
/// Columns of the graph; each shows the longest of its frames, so a hitch
/// stays visible.
const COLUMNS: usize = 72;
/// The rate the colours and the graph's line are measured against.
const TARGET: f64 = 60.0;
/// The frame time at the top of the graph.
const GRAPH_MS: f64 = 40.0;
/// The face of the card's text; GDI takes its own default when it is
/// missing.
const FACE: &str = "Bahnschrift";

/// What the card shows; it is drawn again only when this changes.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Shown {
    /// Frames a second, in tenths.
    fps: u32,
    /// Milliseconds a frame, in tenths.
    ms: u32,
    /// Frames a second of the slowest hundredth of the kept frames.
    low: u32,
    /// Frames shown for each frame made (frame generation); 1 without.
    per: u32,
    /// Of the last second's frames, milliseconds in tenths: the processor's
    /// part (the frame less its waits for the card) and the card's (the
    /// frame less the card's idle time); 0 unknown.
    cpu: u32,
    gpu: u32,
    /// The chips: the picture's heights, the upscaler, frame generation,
    /// ray tracing (`"OFF"` or what is on).
    picture: String,
    upscale: String,
    framegen: String,
    rays: String,
    /// The graph's columns, oldest first: milliseconds in tenths.
    bars: Vec<u16>,
}

/// Whether the counter shows; [`UNREAD`] until the environment was read.
static ON: AtomicU8 = AtomicU8::new(UNREAD);
const UNREAD: u8 = 2;

fn on() -> bool {
    let v = ON.load(Ordering::Acquire);
    if v != UNREAD {
        return v == 1;
    }
    let on = std::env::var("STARROCK_FPS_COUNTER").map_or(true, |v| v.trim() != "0");
    let _ = ON.compare_exchange(UNREAD, u8::from(on), Ordering::AcqRel, Ordering::Acquire);
    ON.load(Ordering::Acquire) == 1
}

/// Shows the counter if it is hidden, hides it if it shows.
pub fn toggle() {
    // Under the clock's lock, so that a card being made as the counter is
    // hidden is not shown after.
    let mut c = clock();
    let on = !on();
    ON.store(u8::from(on), Ordering::Release);
    // Shown again, it counts afresh.
    *c = Clock::new();
    if !on {
        super::hide_counter();
    }
}

/// The processor's and the card's milliseconds of a frame, in tenths
/// (`crate::host`'s frame line, once a second).
static PARTS: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

/// Of the last second's frames: the processor's part of a frame and the
/// card's, in milliseconds.
pub(crate) fn parts(cpu_ms: f64, gpu_ms: f64) {
    for (part, ms) in PARTS.iter().zip([cpu_ms, gpu_ms]) {
        part.store((ms.max(0.0) * 10.0).round() as u32, Ordering::Relaxed);
    }
}

struct Clock {
    last: Option<Instant>,
    times: VecDeque<f32>,
    made: Option<Instant>,
}

impl Clock {
    const fn new() -> Clock {
        Clock { last: None, times: VecDeque::new(), made: None }
    }
}

static CLOCK: Mutex<Clock> = Mutex::new(Clock::new());

fn clock() -> MutexGuard<'static, Clock> {
    CLOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// One of the game's frames reached the host's present.
pub(crate) fn frame() {
    if !on() {
        return;
    }
    let now = Instant::now();
    let mut c = clock();
    if !on() {
        return;
    }
    if let Some(last) = c.last.replace(now) {
        let ms = now.duration_since(last).as_secs_f32() * 1000.0;
        // A second without a frame (a load, the window in the background)
        // starts the record again.
        if ms < 1000.0 {
            if c.times.len() == KEPT {
                c.times.pop_front();
            }
            c.times.push_back(ms);
        } else {
            c.times.clear();
        }
    }
    if c.made.is_some_and(|m| now.duration_since(m) < EVERY) {
        return;
    }
    c.made = Some(now);
    let per = crate::dlssfg::generated_each() + 1;
    let [cpu, gpu] = PARTS.each_ref().map(|p| p.load(Ordering::Relaxed));
    let mut chips = chips(super::output(), per);
    // A live reload of the replacement shaders is said in the first chip for
    // two seconds (`crate::shader_replace`, "SHADERS RELOADED: 3").
    if let Some(said) = crate::shader_replace::shown_note() {
        chips[0] = said;
    }
    if let Some(shown) = Shown::of(&c.times, per, (cpu, gpu), chips) {
        super::show_counter(shown);
    }
}

impl Shown {
    /// What the card shows for frame `times` (oldest first); `None` until a
    /// few frames were timed.
    fn of(
        times: &VecDeque<f32>,
        per: u32,
        (cpu, gpu): (u32, u32),
        chips: [String; 4],
    ) -> Option<Shown> {
        let n = times.len();
        if n < 8 {
            return None;
        }
        // The rate of the last half second.
        let (mut sum, mut k) = (0.0f64, 0u32);
        for &t in times.iter().rev() {
            sum += f64::from(t);
            k += 1;
            if sum >= 500.0 {
                break;
            }
        }
        let ms = sum / f64::from(k.max(1));
        let fps = if ms > 0.0 { 1000.0 / ms } else { 0.0 };
        let mut slowest: Vec<f32> = times.iter().copied().collect();
        slowest.sort_by(|a, b| b.total_cmp(a));
        let worst = f64::from(slowest[(n / 100).min(n - 1)]);
        let low = if worst > 0.0 { (1000.0 / worst).round() as u32 } else { 0 };
        let per_column = (KEPT / COLUMNS).max(1);
        let all: Vec<f32> = times.iter().copied().collect();
        let bars = all
            .rchunks(per_column)
            .take(COLUMNS)
            .map(|chunk| {
                let longest = chunk.iter().copied().fold(0.0f32, f32::max);
                (longest * 10.0).round().min(f32::from(u16::MAX)) as u16
            })
            .rev()
            .collect();
        let [picture, upscale, framegen, rays] = chips;
        Some(Shown {
            fps: (fps * 10.0).round() as u32,
            ms: (ms * 10.0).round() as u32,
            low,
            per: per.max(1),
            cpu,
            gpu,
            picture,
            upscale,
            framegen,
            rays,
            bars,
        })
    }

    /// Made-up figures, for the preview: 58 frames a second with a hitch
    /// every tenth column, or 72 with frame generation, DLSS and rays on.
    #[cfg(test)]
    pub(super) fn sample(framegen: bool) -> Shown {
        let stretch = [168u16, 172, 160, 210, 175, 166, 330, 170, 164, 158];
        let bars: Vec<u16> = (0..COLUMNS).map(|i| stretch[i % 10]).collect();
        let text = |s: &str| s.to_owned();
        if framegen {
            Shown {
                fps: 723,
                ms: 138,
                low: 54,
                per: 2,
                cpu: 112,
                gpu: 131,
                picture: text("1440 \u{2192} 2160"),
                upscale: text("DLSS"),
                framegen: text("2X"),
                rays: text("ON"),
                bars: bars.iter().map(|b| b * 4 / 5).collect(),
            }
        } else {
            Shown {
                fps: 583,
                ms: 171,
                low: 31,
                per: 1,
                cpu: 122,
                gpu: 164,
                picture: text("1080P"),
                upscale: text("OFF"),
                framegen: text("OFF"),
                rays: text("OFF"),
                bars,
            }
        }
    }
}

/// How the picture is made now, for an output `width` by `height` (0 when
/// no card was drawn yet) and `per` frames shown for each made: the heights
/// (scene and output, when they differ), the upscaler, frame generation
/// and ray tracing.
fn chips((width, height): (u32, u32), per: u32) -> [String; 4] {
    let output = if height == 0 { "-".to_owned() } else { format!("{height}P") };
    let picture = if crate::dlss::on() && height > 0 {
        let (_, render) = crate::dlss::render_size(width as i32, height as i32);
        if render as u32 != height { format!("{render} \u{2192} {height}") } else { output }
    } else {
        output
    };
    let upscale = match crate::dlss::upscaler() {
        crate::dlss::DLSS => "DLSS",
        crate::dlss::FSR => "FSR",
        _ => "OFF",
    };
    let framegen = if per > 1 { format!("{per}X") } else { "OFF".to_owned() };
    let rays = if crate::rt::asked() && crate::rt::pool().is_some() { "ON" } else { "OFF" };
    [picture, upscale.to_owned(), framegen, rays.to_owned()]
}

/// The card's size at a scale of `pct`.
pub(super) fn size(pct: u32) -> (u32, u32) {
    (s(290, pct).max(236), s(130, pct).max(106))
}

/// The radius of the card's corners.
pub(super) fn radius(pct: u32) -> u32 {
    s(9, pct).max(5)
}

/// The colour of a rate: mint at 60, cyan close to it, amber at a console's
/// 30 and above, coral below.
fn tier(fps: f64) -> Rgb {
    if fps >= TARGET - 2.0 {
        theme::MINT
    } else if fps >= 45.0 {
        theme::CYAN
    } else if fps >= 30.0 {
        theme::AMBER
    } else {
        theme::CORAL
    }
}

/// The card's picture, `w` by `h`, as bytes of `format` in rows `pitch`
/// apart.
pub(super) fn render(
    shown: &Shown,
    w: u32,
    h: u32,
    pct: u32,
    format: DXGI_FORMAT,
    pitch: usize,
) -> Option<Vec<u8>> {
    let mut c = Canvas::new(w, h)?;
    let line = (pct / 100).max(1);
    let shadow = (pct / 110).max(1) as i32;
    let pad = s(12, pct);
    c.clear(theme::BG);

    // The outline, along the rounded corners too, and the neon edge along
    // the top, pink to cyan.
    let bar = s(3, pct).max(2);
    c.card((w, h), radius(pct), line, bar);

    let fps = f64::from(shown.fps) / 10.0;
    // The large figure, and FPS after it.
    let big = s(42, pct) as i32;
    let figure = format!("{}", fps.round() as u32);
    let top = (bar + s(3, pct)) as i32;
    c.text(pad as i32, top, &figure, FACE, big, true, tier(fps), shadow);
    let after = pad as i32 + c.text_width(&figure, FACE, big, true) + s(5, pct) as i32;
    let small = s(13, pct) as i32;
    let fps_y = top + big - small - s(7, pct) as i32;
    c.text(after, fps_y, "FPS", FACE, small, true, theme::LABEL, shadow);

    // On the right: the frame time and the slowest frames' rate.
    let right = (w - pad) as i32;
    let ms = format!("{:.1} ms", f64::from(shown.ms) / 10.0);
    let mid = s(16, pct) as i32;
    c.text_right(right, top + s(3, pct) as i32, &ms, FACE, mid, false, theme::TEXT, shadow);
    let low = format!("{}", shown.low);
    let tiny = s(12, pct) as i32;
    let second = top + s(24, pct) as i32;
    c.text_right(right, second, &low, FACE, small, true, tier(f64::from(shown.low)), shadow);
    let low_w = c.text_width(&low, FACE, small, true);
    let low_x = right - low_w - s(5, pct) as i32;
    c.text_right(low_x, second + (small - tiny), "1% LOW", FACE, tiny, false, theme::MUTED, shadow);

    // Under the figure: the processor's and the card's time of a frame, the
    // larger (what holds the frame rate back) in amber; frame generation's
    // rate on the right.
    let third = top + big + s(5, pct) as i32;
    let mut at = pad as i32;
    let heavier = shown.gpu.max(shown.cpu);
    for (name, tenths) in [("CPU", shown.cpu), ("GPU", shown.gpu)] {
        c.text(at, third + (small - tiny), name, FACE, tiny, false, theme::MUTED, shadow);
        at += c.text_width(name, FACE, tiny, false) + s(4, pct) as i32;
        let value =
            if tenths == 0 { "-".to_owned() } else { format!("{:.1}", f64::from(tenths) / 10.0) };
        let both = shown.cpu != 0 && shown.gpu != 0;
        let col = if both && tenths == heavier { theme::AMBER } else { theme::TEXT };
        c.text(at, third, &value, FACE, small, true, col, shadow);
        at += c.text_width(&value, FACE, small, true) + s(2, pct) as i32;
        c.text(at, third + (small - tiny), "ms", FACE, tiny, false, theme::MUTED, shadow);
        at += c.text_width("ms", FACE, tiny, false) + s(12, pct) as i32;
    }
    if shown.per > 1 {
        let made = format!("{} FG", (fps * f64::from(shown.per)).round() as u32);
        c.text_right(right, third, &made, FACE, small, true, theme::MINT, shadow);
    }

    // The graph: each column the longest frame of its stretch, with a dotted
    // line where a frame takes a sixtieth of a second.
    let gx0 = pad;
    let gx1 = w - pad;
    let gy1 = h - s(33, pct);
    let gy0 = gy1.saturating_sub(s(26, pct).max(16));
    c.fill_rect(gx0, gy0, gx1, gy1, theme::GRAPH_BG);
    let gh = f64::from(gy1 - gy0);
    let width = f64::from(gx1 - gx0) / COLUMNS as f64;
    let gap = u32::from(width >= 3.0);
    let skip = COLUMNS.saturating_sub(shown.bars.len());
    for (k, &tenths) in shown.bars.iter().enumerate() {
        let ms = f64::from(tenths) / 10.0;
        let x0 = gx0 + ((skip + k) as f64 * width).round() as u32;
        let x1 = gx0 + ((skip + k + 1) as f64 * width).round() as u32;
        let x1 = x1.saturating_sub(gap).max(x0 + 1);
        let tall = ((ms / GRAPH_MS).min(1.0) * gh).round().max(1.0) as u32;
        let col = tier(if ms > 0.0 { 1000.0 / ms } else { 0.0 });
        c.fill_rect(x0, gy1 - tall, x1, gy1, mix(theme::GRAPH_BG, col, 0.55));
        c.fill_rect(x0, gy1 - tall, x1, (gy1 - tall + line).min(gy1), col);
    }
    let target_y = gy1 - ((1000.0 / TARGET / GRAPH_MS) * gh).round() as u32;
    let dash = s(3, pct).max(2);
    let mut x = gx0;
    while x < gx1 {
        c.fill_rect(x, target_y, (x + dash).min(gx1), target_y + line, theme::TEXT);
        x += dash * 2;
    }

    // The chips: what each is in grey, its state in colour. Where they do
    // not fit (small text is wider for its size), they are set closer, and
    // then the upscaler's chip shows only which one runs.
    let chip_h = s(18, pct);
    let chip_y = gy1 + s(7, pct);
    let chips: [(&str, &str, Rgb); 4] = [
        ("", shown.picture.as_str(), theme::CYAN),
        ("UPSCALE", shown.upscale.as_str(), theme::MINT),
        ("FG", shown.framegen.as_str(), theme::MINT),
        ("RT", shown.rays.as_str(), theme::PINK),
    ];
    // The ways to set them, loosest first: the chip's room on either side of
    // its text, the room between chips, and whether the upscaler's chip
    // leaves out its name when it shows which one runs.
    let ways = [
        (s(5, pct), s(4, pct), false),
        (s(4, pct), s(3, pct), false),
        (s(4, pct), s(3, pct), true),
    ];
    let name_gap = s(4, pct) as i32;
    let label = |name: &'static str, state: &str, short: bool| {
        if short && name == "UPSCALE" && state != "OFF" { "" } else { name }
    };
    // A chip's text: its name's width with the gap after it, and its state's.
    let widths = |c: &mut Canvas, short: bool| {
        chips.map(|(name, state, _)| {
            let name = label(name, state, short);
            let name_w =
                if name.is_empty() { 0 } else { c.text_width(name, FACE, tiny, false) + name_gap };
            (name_w + c.text_width(state, FACE, tiny, true)) as u32
        })
    };
    let (mut way, mut texts) = (ways[2], [0; 4]);
    for w in ways {
        texts = widths(&mut c, w.2);
        let all: u32 = texts.iter().map(|t| t + 2 * w.0).sum::<u32>() + 3 * w.1;
        way = w;
        if gx0 + all <= gx1 {
            break;
        }
    }
    let (inside, between, short) = way;
    let mut at = gx0;
    for ((name, state, on), text_w) in chips.into_iter().zip(texts) {
        let name = label(name, state, short);
        let col = if state == "OFF" { theme::MUTED } else { on };
        let chip_w = text_w + 2 * inside;
        if at + chip_w > gx1 {
            break;
        }
        c.fill_rect(at, chip_y, at + chip_w, chip_y + chip_h, theme::ROW_HI);
        let under = mix(theme::ROW_HI, col, 0.6);
        c.fill_rect(at, chip_y + chip_h - line, at + chip_w, chip_y + chip_h, under);
        let tx = (at + inside) as i32;
        let ty = chip_y as i32 + (chip_h as i32 - tiny) / 2 - 1;
        let mut state_x = tx;
        if !name.is_empty() {
            c.text(tx, ty, name, FACE, tiny, false, theme::MUTED, shadow);
            state_x += c.text_width(name, FACE, tiny, false) + name_gap;
        }
        c.text(state_x, ty, state, FACE, tiny, true, col, shadow);
        at += chip_w + between;
    }
    c.pack(format, pitch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_follow_the_rate() {
        assert_eq!(tier(60.0), theme::MINT);
        assert_eq!(tier(50.0), theme::CYAN);
        assert_eq!(tier(35.0), theme::AMBER);
        assert_eq!(tier(20.0), theme::CORAL);
    }

    fn chips() -> [String; 4] {
        ["1080P", "OFF", "OFF", "OFF"].map(str::to_owned)
    }

    #[test]
    fn nothing_shows_until_a_few_frames_were_timed() {
        let times: VecDeque<f32> = [16.7; 7].into_iter().collect();
        assert!(Shown::of(&times, 1, (0, 0), chips()).is_none());
    }

    #[test]
    fn the_rate_the_lows_and_the_graph_come_from_the_times() {
        // 98 frames of 10 ms and two of 50 ms, the newest last.
        let mut times: VecDeque<f32> = std::iter::repeat_n(10.0, 98).collect();
        times.extend([50.0, 50.0]);
        let shown = Shown::of(&times, 2, (80, 95), chips()).unwrap();
        // The last half second: the two long frames and 40 of 10 ms.
        assert_eq!(shown.ms, 119);
        assert_eq!(shown.fps, 840);
        // The slowest hundredth is of the long frames: 20 a second.
        assert_eq!(shown.low, 20);
        assert_eq!((shown.per, shown.cpu, shown.gpu), (2, 80, 95));
        // A column each five frames; the newest holds the long frame.
        assert_eq!(shown.bars.len(), 20);
        assert_eq!(shown.bars.last(), Some(&500));
        assert_eq!(shown.bars[0], 100);
    }

    #[test]
    fn parts_are_kept_in_tenths_and_never_below_nothing() {
        parts(12.26, -0.4);
        let [cpu, gpu] = PARTS.each_ref().map(|p| p.load(Ordering::Relaxed));
        assert_eq!((cpu, gpu), (123, 0));
    }
}
