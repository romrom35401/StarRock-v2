//! The shaders' progress, at the top of the picture: while host pipelines
//! are being made (`crate::pipeline`), a card in the counter's style with
//! how many of the batch are made, its share, and a bar of it; while the
//! game is held at its menu for them, a line saying it waits for this once.

use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

use super::canvas::{Canvas, mix, theme};
use super::s;

/// The face of the card's text; GDI takes its own default when it is
/// missing.
const FACE: &str = "Bahnschrift";
const KICKER: &str = "STARROCK";
const TITLE: &str = "PREPARING SHADERS";
const HELD: &str = "ONE TIME ONLY. THE GAME STARTS WHEN THIS IS DONE.";

/// What the card shows; it is drawn again only when this changes.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Shown {
    made: u64,
    of: u64,
    /// The game waits at its menu until the batch is made.
    held: bool,
}

impl Shown {
    pub(super) fn new(made: u64, of: u64, held: bool) -> Shown {
        Shown { made: made.min(of), of, held }
    }

    /// The share made, in percent; all of an empty batch.
    fn percent(&self) -> u64 {
        if self.of == 0 { 100 } else { self.made * 100 / self.of }
    }
}

/// Where the card's parts stand at a scale of `pct`, top to bottom.
struct Layout {
    /// The neon edge's height.
    bar: u32,
    kicker: u32,
    title: u32,
    track: u32,
    track_h: u32,
    /// The held line's top, when it shows.
    note: Option<u32>,
    height: u32,
}

/// Text sizes, before scaling: the kicker and the held line, the count,
/// the title and the share.
const SMALL: u32 = 11;
const COUNT: u32 = 13;
const BIG: u32 = 18;

fn layout(shown: &Shown, pct: u32) -> Layout {
    let bar = s(3, pct).max(2);
    let kicker = bar + s(9, pct);
    let title = kicker + s(14, pct);
    let track = title + s(BIG + 8, pct);
    let track_h = s(6, pct).max(4);
    let below = track + track_h;
    let (note, height) = if shown.held {
        let note = below + s(9, pct);
        (Some(note), note + s(SMALL + 11, pct))
    } else {
        (None, below + s(13, pct))
    };
    Layout { bar, kicker, title, track, track_h, note, height }
}

/// The card's size at a scale of `pct`.
pub(super) fn size(shown: &Shown, pct: u32) -> (u32, u32) {
    (s(420, pct).max(340), layout(shown, pct).height)
}

/// The radius of the card's corners, the counter's.
pub(super) fn radius(pct: u32) -> u32 {
    super::counter::radius(pct)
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
    let l = layout(shown, pct);
    let mut c = Canvas::new(w, h)?;
    let line = (pct / 100).max(1);
    let shadow = (pct / 110).max(1) as i32;
    let pad = s(14, pct);
    c.clear(theme::BG);
    c.card((w, h), radius(pct), line, l.bar);

    // The kicker and the title on the left; the count and the share on
    // the right, on the same lines.
    let (left, right) = (pad as i32, (w - pad) as i32);
    let (small, count, big) = (s(SMALL, pct) as i32, s(COUNT, pct) as i32, s(BIG, pct) as i32);
    c.text(left, l.kicker as i32, KICKER, FACE, small, true, theme::PINK, shadow);
    c.text(left, l.title as i32, TITLE, FACE, big, true, theme::TEXT, shadow);
    let made = format!("{} / {}", shown.made, shown.of);
    // The count stands on the kicker's baseline.
    let count_y = l.kicker as i32 + small - count;
    c.text_right(right, count_y, &made, FACE, count, false, theme::LABEL, shadow);
    let percent = format!("{}%", shown.percent());
    c.text_right(right, l.title as i32, &percent, FACE, big, true, theme::CYAN, shadow);

    // The track, and the part made on it, pink to cyan along the whole
    // track's length.
    let (x0, x1) = (pad, w - pad);
    let (y0, th) = (l.track, l.track_h);
    c.fill_round(x0 as i32, y0 as i32, x1 as i32, (y0 + th) as i32, (th / 2) as i32, theme::ROW_HI);
    let span = x1 - x0;
    let filled =
        if shown.of == 0 { span } else { (u64::from(span) * shown.made / shown.of) as u32 };
    if filled > 0 {
        let end = x0 + filled.max(th);
        let colour = |x: u32| mix(theme::PINK, theme::CYAN, (x - x0) as f32 / span.max(1) as f32);
        let (cy, half) = (y0 as f32 + th as f32 / 2.0, th as f32 / 2.0);
        // Round ends, and the straight part between them a column at a time.
        c.dot(x0 as f32 + half, cy, th as f32, colour(x0));
        c.dot(end as f32 - half, cy, th as f32, colour(end - th / 2));
        for x in x0 + th / 2..end - th / 2 {
            c.fill_rect(x, y0, x + 1, y0 + th, colour(x));
        }
    }

    if let Some(note) = l.note {
        c.text(left, note as i32, HELD, FACE, small, false, theme::MUTED, shadow);
    }
    c.pack(format, pitch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_share_is_of_the_batch() {
        assert_eq!(Shown::new(0, 40, false).percent(), 0);
        assert_eq!(Shown::new(39, 40, false).percent(), 97);
        assert_eq!(Shown::new(0, 0, false).percent(), 100);
        // More made than counted (the queue's count is read a moment
        // apart) shows the whole.
        assert_eq!(Shown::new(41, 40, false), Shown::new(40, 40, false));
    }

    #[test]
    fn the_held_line_makes_the_card_taller() {
        for pct in [95, 117, 234] {
            let (w, plain) = size(&Shown::new(1, 2, false), pct);
            let (w2, held) = size(&Shown::new(1, 2, true), pct);
            assert_eq!(w, w2);
            assert!(held > plain);
            let l = layout(&Shown::new(1, 2, true), pct);
            assert!(l.kicker < l.title && l.title < l.track && l.track < l.note.unwrap());
            assert!(l.note.unwrap() + s(SMALL, pct) < l.height);
        }
    }

    #[test]
    fn every_line_fits_the_card() {
        let pct = 117;
        let (w, _) = size(&Shown::new(1, 2, true), pct);
        let mut c = Canvas::new(8, 8).unwrap();
        let room = (w - 2 * s(14, pct)) as i32;
        assert!(c.text_width(HELD, FACE, s(SMALL, pct) as i32, false) <= room);
        let title = c.text_width(TITLE, FACE, s(BIG, pct) as i32, true);
        let share = c.text_width("100%", FACE, s(BIG, pct) as i32, true);
        assert!(title + share + s(16, pct) as i32 <= room);
    }
}
