//! What we draw over the game's picture: the settings menu in the middle
//! ([`menu`]), the frame-rate counter in the top left corner ([`counter`])
//! and the shaders' progress at the top ([`progress`]). Each is a card
//! drawn on a [`canvas`] and copied over the frame as it is presented.
//!
//! Each place shows one card or none. A card is drawn on the processor
//! when what it shows changes, or the output does, into an upload buffer
//! of its own; each present while it shows copies that buffer into the
//! back buffer, a copy for each row of its rounded corners so they stay
//! round ([`record`], on both paths a picture reaches the swap chain by).
//! With nothing shown a present reads one flag and does nothing else.

pub mod canvas;
pub mod counter;
pub mod menu;
mod progress;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// The scale everything is drawn at, in hundredths: 117 at 1080 rows of
/// output, in step with the output's height (`STARROCK_UI_PCT` fixes it).
pub(crate) fn scale_pct(height: u32) -> u32 {
    std::env::var("STARROCK_UI_PCT")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|&s| s >= 50)
        .unwrap_or_else(|| ((height * 117) / 1080).clamp(95, 275))
}

/// `base` pixels at a scale of `pct`.
#[inline]
pub fn s(base: u32, pct: u32) -> u32 {
    ((base * pct) + 50) / 100
}

/// Where a card is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// The middle of the output: the menu.
    Middle = 0,
    /// The top left corner: the counter.
    Corner = 1,
    /// The middle of the top: the shaders' progress.
    Top = 2,
}

const PLACES: [Place; 3] = [Place::Middle, Place::Corner, Place::Top];

/// What a card shows.
#[derive(Clone, PartialEq)]
enum Content {
    Menu(menu::View),
    Counter(counter::Shown),
    Progress(progress::Shown),
}

impl Content {
    fn size(&self, pct: u32) -> (u32, u32) {
        match self {
            Content::Menu(_) => menu::size(pct),
            Content::Counter(_) => counter::size(pct),
            Content::Progress(p) => progress::size(p, pct),
        }
    }

    fn radius(&self, pct: u32) -> u32 {
        match self {
            Content::Menu(_) => menu::radius(pct),
            Content::Counter(_) => counter::radius(pct),
            Content::Progress(_) => progress::radius(pct),
        }
    }

    fn render(
        &self,
        (w, h): (u32, u32),
        pct: u32,
        format: DXGI_FORMAT,
        pitch: usize,
    ) -> Option<Vec<u8>> {
        match self {
            Content::Menu(v) => menu::render(v, w, h, pct, format, pitch),
            Content::Counter(c) => counter::render(c, w, h, pct, format, pitch),
            Content::Progress(p) => progress::render(p, w, h, pct, format, pitch),
        }
    }
}

/// What each place shows, with a number that is new at each change (over
/// all places); `None` where nothing shows.
struct Showing {
    changes: u64,
    places: [Option<(u64, Content)>; 3],
}

static SHOWING: Mutex<Showing> = Mutex::new(Showing { changes: 0, places: [None, None, None] });
/// Whether any place shows a card: the one thing a present reads while
/// none does. Changed under [`SHOWING`]'s lock only.
static SHOWN: AtomicBool = AtomicBool::new(false);

fn showing() -> MutexGuard<'static, Showing> {
    SHOWING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Shows `content` at `place` from the next present on; the same as shows
/// there already changes nothing (and is not drawn again).
fn put(place: Place, content: Content) {
    let mut s = showing();
    if s.places[place as usize].as_ref().is_some_and(|(_, c)| *c == content) {
        return;
    }
    s.changes += 1;
    let number = s.changes;
    s.places[place as usize] = Some((number, content));
    SHOWN.store(true, Ordering::Release);
}

/// Shows nothing at `place` from the next present on.
fn take_away(place: Place) {
    let mut s = showing();
    s.places[place as usize] = None;
    SHOWN.store(s.places.iter().any(Option::is_some), Ordering::Release);
}

/// Shows the settings menu as `view` has it, from the next present on.
pub fn show_menu(view: menu::View) {
    put(Place::Middle, Content::Menu(view));
}

/// Shows no settings menu from the next present on.
pub fn hide_menu() {
    take_away(Place::Middle);
}

fn show_counter(shown: counter::Shown) {
    put(Place::Corner, Content::Counter(shown));
}

fn hide_counter() {
    take_away(Place::Corner);
}

/// Shows the shaders' progress at the top: `made` of `of` host pipelines,
/// `held` while the game waits at its menu for them.
pub(crate) fn show_progress(made: u64, of: u64, held: bool) {
    put(Place::Top, Content::Progress(progress::Shown::new(made, of, held)));
}

/// Shows no progress at the top from the next present on.
pub(crate) fn hide_progress() {
    take_away(Place::Top);
}

/// Whether a card is to be copied over the frame.
pub(crate) fn shown() -> bool {
    SHOWN.load(Ordering::Acquire)
}

/// The output's width and height at the last present that drew a card
/// (for the counter's picture size); 0 before.
static OUTPUT: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

fn output() -> (u32, u32) {
    (OUTPUT[0].load(Ordering::Relaxed), OUTPUT[1].load(Ordering::Relaxed))
}

/// A card drawn into an upload buffer laid out as a texture of the back
/// buffer's format, where it goes on the output, and the rows it is copied
/// by.
struct Card {
    buffer: ID3D12Resource,
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    at: (u32, u32),
    rows: Vec<(u32, u32, u32, u32)>,
}

/// What a place last had drawn: the number of its content and the output
/// (width, height, format) it was drawn for; no card when it did not fit
/// or could not be drawn, not tried again until either changes. A card
/// drawn anew takes a new buffer: the one before lives on with the lists
/// that copy from it.
struct Drawn {
    number: u64,
    output: (u32, u32, i32),
    card: Option<Card>,
}

static DRAWN: Mutex<[Option<Drawn>; 3]> = Mutex::new([None, None, None]);

/// Bytes of a texel of `format`, for the formats a card is packed in.
fn texel_bytes(format: DXGI_FORMAT) -> Option<u64> {
    match format {
        DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM => Some(4),
        DXGI_FORMAT_R10G10B10A2_UNORM => Some(4),
        DXGI_FORMAT_R16G16B16A16_FLOAT => Some(8),
        _ => None,
    }
}

/// Bytes from one row of a card `w` wide to the next, as a copy from a
/// buffer wants them.
fn pitch_of(w: u32, bytes: u64) -> u64 {
    (u64::from(w) * bytes).next_multiple_of(u64::from(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT))
}

/// Where a card `w` by `h` goes at `place` on an output `width` by
/// `height`; `None` if it does not fit.
fn spot(
    place: Place,
    (width, height): (u32, u32),
    (w, h): (u32, u32),
    pct: u32,
) -> Option<(u32, u32)> {
    let margin = s(10, pct);
    let (x, y) = match place {
        Place::Middle => (width.checked_sub(w)? / 2, height.checked_sub(h)? / 2),
        Place::Corner => (margin, margin),
        Place::Top => (width.checked_sub(w)? / 2, margin),
    };
    (x + w <= width && y + h <= height).then_some((x, y))
}

/// Records into `list` the copies of the cards shown into `back` (in the
/// copy-destination state, `width` x `height` of `format`), drawing a card
/// first if what it shows or the output changed. Returns the buffers
/// copied from, which the caller keeps until the list has run; `None` if
/// nothing was recorded.
pub(crate) fn record(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
) -> Option<Vec<ID3D12Resource>> {
    OUTPUT[0].store(width, Ordering::Relaxed);
    OUTPUT[1].store(height, Ordering::Relaxed);
    let bytes = texel_bytes(format)?;
    let output = (width, height, format.0);
    let mut drawn = DRAWN.lock().unwrap_or_else(|e| e.into_inner());
    let mut used = Vec::new();
    for place in PLACES {
        let d = &mut drawn[place as usize];
        // What shows there, taken out of the lock only when it is not what
        // was drawn: a card is drawn outside it.
        let wanted = {
            let s = showing();
            let drawn_as = d.as_ref().map(|d| (d.number, d.output));
            match &s.places[place as usize] {
                None => continue,
                Some((n, _)) if drawn_as == Some((*n, output)) => None,
                Some((n, c)) => Some((*n, c.clone())),
            }
        };
        if let Some((number, content)) = wanted {
            let card = draw(host, &content, place, format, bytes, (width, height));
            *d = Some(Drawn { number, output, card });
        }
        if let Some(card) = d.as_ref().and_then(|d| d.card.as_ref()) {
            copy(list, back, card);
            used.push(card.buffer.clone());
        }
    }
    (!used.is_empty()).then_some(used)
}

/// `content` drawn for `place` on an output of `format`, `bytes` a texel,
/// into a new upload buffer.
fn draw(
    host: &crate::host::Host,
    content: &Content,
    place: Place,
    format: DXGI_FORMAT,
    bytes: u64,
    output: (u32, u32),
) -> Option<Card> {
    let pct = scale_pct(output.1);
    let (w, h) = content.size(pct);
    let at = spot(place, output, (w, h), pct)?;
    let pitch = pitch_of(w, bytes);
    let size = pitch * u64::from(h);
    let pixels = content.render((w, h), pct, format, pitch as usize)?;
    if (pixels.len() as u64) < size {
        return None;
    }
    let (buffer, data) = host.upload_buffer(crate::hostmem::Pool::Upload, size)?;
    // SAFETY: the new buffer is mapped for `size` bytes and nothing reads
    // it yet; `pixels` holds at least as many.
    unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr(), data, size as usize) };
    let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
        Offset: 0,
        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
            Format: format,
            Width: w,
            Height: h,
            Depth: 1,
            RowPitch: pitch as u32,
        },
    };
    Some(Card { buffer, footprint, at, rows: canvas::card_rows(content.radius(pct), (w, h)) })
}

/// Records the copy of `card` into `back`, row by row.
fn copy(list: &ID3D12GraphicsCommandList, back: &ID3D12Resource, card: &Card) {
    let from = D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed pointer the location never releases.
        pResource: unsafe { std::mem::transmute_copy(&card.buffer) },
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: card.footprint },
    };
    let to = D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: as above.
        pResource: unsafe { std::mem::transmute_copy(back) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    };
    let (x, y) = card.at;
    for &(top, bottom, left, right) in &card.rows {
        let part = D3D12_BOX { left, top, front: 0, right, bottom, back: 1 };
        // SAFETY: an open list; the back buffer is a copy destination that
        // holds the card at (x, y) ([`spot`]); the caller keeps the buffer
        // until the list has run.
        unsafe { list.CopyTextureRegion(&to, x + left, y + top, 0, &from, Some(&part)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_aligned_for_a_copy() {
        assert_eq!(pitch_of(1, 4), 256);
        assert_eq!(pitch_of(64, 4), 256);
        assert_eq!(pitch_of(65, 4), 512);
        assert_eq!(pitch_of(300, 8), 2560);
        assert_eq!(texel_bytes(DXGI_FORMAT_R16G16B16A16_FLOAT), Some(8));
        assert_eq!(texel_bytes(DXGI_FORMAT_R10G10B10A2_UNORM), Some(4));
        assert_eq!(texel_bytes(DXGI_FORMAT_R32G32B32A32_FLOAT), None);
    }

    #[test]
    fn cards_go_to_their_places_or_not_at_all() {
        let out = (1920, 1080);
        assert_eq!(spot(Place::Middle, out, (920, 680), 100), Some((500, 200)));
        assert_eq!(spot(Place::Corner, out, (300, 100), 117), Some((12, 12)));
        assert_eq!(spot(Place::Top, out, (420, 100), 100), Some((750, 10)));
        assert_eq!(spot(Place::Middle, (800, 600), (940, 660), 100), None);
        assert_eq!(spot(Place::Corner, (300, 200), (295, 100), 100), None);
        assert_eq!(spot(Place::Top, (1920, 100), (420, 95), 100), None);
    }

    #[test]
    fn the_scale_follows_the_height() {
        if std::env::var_os("STARROCK_UI_PCT").is_some() {
            return;
        }
        assert_eq!(scale_pct(1080), 117);
        assert_eq!(scale_pct(2160), 234);
        assert_eq!(scale_pct(480), 95);
        assert_eq!(s(10, 117), 12);
    }

    /// `px` (B8G8R8A8, rows `w` texels apart) as a .bmp at `path`, grey
    /// outside the card's rounded rows as the game would be behind it.
    fn write_bmp(path: &std::path::Path, px: &[u8], (w, h): (u32, u32), r: u32) {
        let pitch = (w * 4) as usize;
        let mut img = vec![0x40u8; pitch * h as usize];
        for (top, bottom, left, right) in canvas::card_rows(r, (w, h)) {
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

    /// Writes the counter and the progress cards in a few states, at the
    /// scales of 1080 and 2160 rows, to `STARROCK_UI_PREVIEW` (a folder) as
    /// .bmp files, to look at them without the game.
    #[test]
    #[ignore = "writes pictures; run with STARROCK_UI_PREVIEW=<folder>"]
    fn preview() {
        let Some(dir) = std::env::var_os("STARROCK_UI_PREVIEW") else { return };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cards = [
            ("counter-60", Content::Counter(counter::Shown::sample(false))),
            ("counter-fg", Content::Counter(counter::Shown::sample(true))),
            ("progress-held", Content::Progress(progress::Shown::new(1234, 5678, true))),
            ("progress-play", Content::Progress(progress::Shown::new(36, 40, false))),
            ("progress-start", Content::Progress(progress::Shown::new(0, 23456, true))),
        ];
        for pct in [117, 234] {
            for (name, content) in &cards {
                let (w, h) = content.size(pct);
                let format = DXGI_FORMAT_B8G8R8A8_UNORM;
                let px = content.render((w, h), pct, format, (w * 4) as usize).unwrap();
                write_bmp(&dir.join(format!("{name}-{pct}.bmp")), &px, (w, h), content.radius(pct));
            }
        }
    }
}
