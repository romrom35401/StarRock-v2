//! The canvas everything we show over the game is drawn on: the settings
//! menu, the frame-rate counter and the shaders' progress. Text in any
//! weight of a face (GDI's own smoothing), rounded shapes with soft edges,
//! the cards' rounded outline, and the picture packed into a back buffer's
//! format.

use std::ffi::c_void;
use windows::Win32::Graphics::Dxgi::Common::*;

/// RGB tuple (0..=255).
pub type Rgb = (u8, u8, u8);

/// Refined Vice City color palette.
pub mod theme {
    use super::Rgb;
    pub const BG: Rgb = (17, 13, 28);         // #110D1C deep twilight plum
    pub const BORDER: Rgb = (58, 43, 82);     // #3A2B52 subtle card border
    pub const DIVIDER: Rgb = (42, 32, 61);    // #2A203D section divider
    pub const ROW_HI: Rgb = (35, 26, 56);     // #231A38 active row highlight
    pub const GRAPH_BG: Rgb = (24, 18, 40);   // #181228 sparkline track
    pub const PINK: Rgb = (255, 79, 163);     // #FF4FA3 Vice neon pink
    pub const CYAN: Rgb = (92, 235, 255);     // #5CEBFF Vice electric cyan
    pub const MINT: Rgb = (92, 255, 184);     // #5CFFB8 active / ON / FG
    pub const AMBER: Rgb = (255, 184, 92);    // #FFB85C changed (*) / notice
    pub const CORAL: Rgb = (255, 110, 140);   // #FF6E8C warning / dropped > 0
    pub const TEXT: Rgb = (232, 226, 244);    // #E8E2F4 crisp off-white
    pub const LABEL: Rgb = (198, 190, 218);   // #C6BEDA secondary label
    pub const MUTED: Rgb = (146, 136, 172);   // #9288AC hints / OFF / footer
    pub const SHADOW: Rgb = (5, 3, 10);       // #05030A 1px drop shadow
}

#[repr(C)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[repr(C)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 1],
}

#[repr(C)]
struct GdiSize {
    cx: i32,
    cy: i32,
}

#[repr(C)]
#[derive(Default)]
struct TextMetric {
    height: i32,
    ascent: i32,
    descent: i32,
    internal_leading: i32,
    external_leading: i32,
    ave_char_width: i32,
    max_char_width: i32,
    weight: i32,
    overhang: i32,
    digitized_aspect_x: i32,
    digitized_aspect_y: i32,
    first_char: u16,
    last_char: u16,
    default_char: u16,
    break_char: u16,
    italic: u8,
    underlined: u8,
    struck_out: u8,
    pitch_and_family: u8,
    char_set: u8,
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn DeleteDC(hdc: *mut c_void) -> i32;
    fn CreateDIBSection(
        hdc: *mut c_void,
        pbmi: *const BitmapInfo,
        usage: u32,
        ppv_bits: *mut *mut c_void,
        hsection: *mut c_void,
        offset: u32,
    ) -> *mut c_void;
    fn SelectObject(hdc: *mut c_void, h: *mut c_void) -> *mut c_void;
    fn DeleteObject(ho: *mut c_void) -> i32;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strikeout: u32,
        charset: u32,
        out_prec: u32,
        clip_prec: u32,
        quality: u32,
        pitch_family: u32,
        face: *const u16,
    ) -> *mut c_void;
    fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    fn TextOutW(hdc: *mut c_void, x: i32, y: i32, lpstring: *const u16, c: i32) -> i32;
    fn GetTextExtentPoint32W(hdc: *mut c_void, lpstring: *const u16, c: i32, psizl: *mut GdiSize) -> i32;
    fn GetTextMetricsW(hdc: *mut c_void, lptm: *mut TextMetric) -> i32;
    fn GdiFlush() -> i32;
}

const TRANSPARENT: i32 = 1;
const ANTIALIASED_QUALITY: u32 = 4;
const FW_NORMAL: i32 = 400;
const FW_BOLD: i32 = 700;

fn colorref((r, g, b): Rgb) -> u32 {
    u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16)
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// A face at a size (pixels of its em) and a weight (400 regular, 700 bold).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Font<'a> {
    pub face: &'a str,
    pub px: i32,
    pub weight: i32,
}

impl<'a> Font<'a> {
    pub const fn new(face: &'a str, px: i32, weight: i32) -> Font<'a> {
        Font { face, px, weight }
    }
}

pub struct Canvas {
    hdc: *mut c_void,
    bmp: *mut c_void,
    old_bmp: *mut c_void,
    bits: *mut u8,
    pub width: u32,
    pub height: u32,
    /// Fonts made so far, kept until the canvas goes: (face, px, weight, font).
    fonts: Vec<(String, i32, i32, *mut c_void)>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Option<Canvas> {
        if width == 0 || height == 0 {
            return None;
        }
        unsafe {
            let hdc = CreateCompatibleDC(std::ptr::null_mut());
            if hdc.is_null() {
                return None;
            }
            let bmi = BitmapInfo {
                header: BitmapInfoHeader {
                    bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                    bi_width: width as i32,
                    bi_height: -(height as i32),
                    bi_planes: 1,
                    bi_bit_count: 32,
                    bi_compression: 0,
                    bi_size_image: 0,
                    bi_x_pels_per_meter: 0,
                    bi_y_pels_per_meter: 0,
                    bi_clr_used: 0,
                    bi_clr_important: 0,
                },
                colors: [0],
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(hdc, &bmi, 0, &mut bits, std::ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                DeleteDC(hdc);
                return None;
            }
            let old_bmp = SelectObject(hdc, bmp);
            SetBkMode(hdc, TRANSPARENT);
            Some(Canvas { hdc, bmp, old_bmp, bits: bits.cast::<u8>(), width, height, fonts: Vec::new() })
        }
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        let len = (self.width as usize) * (self.height as usize) * 4;
        unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
    }

    pub fn clear(&mut self, (r, g, b): Rgb) {
        let px = [b, g, r, 0xFF];
        // The bits are a page-aligned DIB: all of them are whole words.
        let (head, words, tail) = unsafe { self.pixels_mut().align_to_mut::<u32>() };
        words.fill(u32::from_ne_bytes(px));
        for chunk in head.chunks_exact_mut(4).chain(tail.chunks_exact_mut(4)) {
            chunk.copy_from_slice(&px);
        }
    }

    pub fn fill_rect(&mut self, x0: u32, y0: u32, x1: u32, y1: u32, (r, g, b): Rgb) {
        let x0 = x0.min(self.width);
        let x1 = x1.min(self.width);
        let y0 = y0.min(self.height);
        let y1 = y1.min(self.height);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let w = self.width as usize;
        let px = [b, g, r, 0xFF];
        let buf = self.pixels_mut();
        for y in y0..y1 {
            let row = (y as usize) * w * 4;
            let span = &mut buf[row + x0 as usize * 4..row + x1 as usize * 4];
            for chunk in span.chunks_exact_mut(4) {
                chunk.copy_from_slice(&px);
            }
        }
    }

    /// The GDI font of `f`, made once per canvas.
    fn font(&mut self, f: Font) -> *mut c_void {
        let px = f.px.max(8);
        if let Some(&(.., font)) = self.fonts.iter().find(|(face, p, w, _)| face == f.face && *p == px && *w == f.weight) {
            return font;
        }
        let face_w = wide_z(f.face);
        let font = unsafe { CreateFontW(-px, 0, 0, 0, f.weight, 0, 0, 0, 0, 0, 0, ANTIALIASED_QUALITY, 0, face_w.as_ptr()) };
        if !font.is_null() {
            self.fonts.push((f.face.to_owned(), px, f.weight, font));
        }
        font
    }

    /// Runs `with` with the font of `f` chosen into the canvas.
    fn with_font<T>(&mut self, f: Font, with: impl FnOnce(*mut c_void) -> T) -> T {
        let font = self.font(f);
        let old = if font.is_null() { std::ptr::null_mut() } else { unsafe { SelectObject(self.hdc, font) } };
        let out = with(self.hdc);
        if !old.is_null() {
            unsafe { SelectObject(self.hdc, old) };
        }
        out
    }

    /// `text` in `f` with its top left at `x`, `y`, with a drop shadow
    /// `shadow_px` down and right of it when that is not 0.
    pub fn put(&mut self, x: i32, y: i32, text: &str, f: Font, color: Rgb, shadow_px: i32) {
        if text.is_empty() {
            return;
        }
        let utf16: Vec<u16> = text.encode_utf16().collect();
        self.with_font(f, |hdc| unsafe {
            if shadow_px > 0 {
                SetTextColor(hdc, colorref(theme::SHADOW));
                TextOutW(hdc, x + shadow_px, y + shadow_px, utf16.as_ptr(), utf16.len() as i32);
            }
            SetTextColor(hdc, colorref(color));
            TextOutW(hdc, x, y, utf16.as_ptr(), utf16.len() as i32);
        });
    }

    /// How wide `text` is in `f`, in pixels.
    pub fn measure(&mut self, text: &str, f: Font) -> i32 {
        if text.is_empty() {
            return 0;
        }
        let utf16: Vec<u16> = text.encode_utf16().collect();
        self.with_font(f, |hdc| {
            let mut sz = GdiSize { cx: 0, cy: 0 };
            unsafe { GetTextExtentPoint32W(hdc, utf16.as_ptr(), utf16.len() as i32, &mut sz) };
            sz.cx
        })
    }

    /// The top to draw upper-case text in `f` at for its capitals to sit
    /// centred on `mid`.
    pub fn top_for(&mut self, mid: i32, f: Font) -> i32 {
        let ascent = self.with_font(f, |hdc| {
            let mut tm = TextMetric::default();
            unsafe { GetTextMetricsW(hdc, &mut tm) };
            tm.ascent
        });
        // Capitals are about seven tenths of the em high in the faces used.
        mid - ascent + (f.px.max(8) * 7 + 10) / 20
    }

    /// `text` broken at spaces into lines no wider than `width` in `f`.
    pub fn wrap(&mut self, text: &str, f: Font, width: i32) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        let mut line = String::new();
        for word in text.split_whitespace() {
            let longer = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
            if line.is_empty() || self.measure(&longer, f) <= width {
                line = longer;
            } else {
                lines.push(std::mem::replace(&mut line, word.to_owned()));
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
        lines
    }

    pub fn text(
        &mut self,
        x: i32,
        y: i32,
        text: &str,
        face: &str,
        px_height: i32,
        bold: bool,
        color: Rgb,
        shadow_px: i32,
    ) {
        self.put(x, y, text, Font::new(face, px_height, if bold { FW_BOLD } else { FW_NORMAL }), color, shadow_px);
    }

    /// How wide `text` is drawn in `face` at `px_height`, in pixels.
    pub fn text_width(&mut self, text: &str, face: &str, px_height: i32, bold: bool) -> i32 {
        self.measure(text, Font::new(face, px_height, if bold { FW_BOLD } else { FW_NORMAL }))
    }

    pub fn text_right(
        &mut self,
        right_x: i32,
        y: i32,
        text: &str,
        face: &str,
        px_height: i32,
        bold: bool,
        color: Rgb,
        shadow_px: i32,
    ) {
        let f = Font::new(face, px_height, if bold { FW_BOLD } else { FW_NORMAL });
        let w = self.measure(text, f);
        self.put(right_x - w, y, text, f, color, shadow_px);
    }

    /// Lays `col` over the pixel at `x`, `y` by `alpha` (0 to 1).
    fn blend(&mut self, x: i32, y: i32, (r, g, b): Rgb, alpha: f32) {
        if alpha <= 0.0 || x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let at = (y as usize * self.width as usize + x as usize) * 4;
        let buf = self.pixels_mut();
        if alpha >= 1.0 {
            buf[at..at + 3].copy_from_slice(&[b, g, r]);
            return;
        }
        let a = alpha;
        for (k, c) in [b, g, r].into_iter().enumerate() {
            let was = f32::from(buf[at + k]);
            buf[at + k] = (was + (f32::from(c) - was) * a).round() as u8;
        }
    }

    /// A rectangle from `x0`, `y0` to `x1`, `y1` with corners of radius `r`,
    /// its edges soft; `ring` > 0 draws only an outline that thick.
    fn round(&mut self, (x0, y0, x1, y1): (f32, f32, f32, f32), r: f32, ring: f32, col: Rgb) {
        let (hw, hh) = ((x1 - x0) / 2.0, (y1 - y0) / 2.0);
        if hw <= 0.0 || hh <= 0.0 {
            return;
        }
        let r = r.clamp(0.0, hw.min(hh));
        let (cx, cy) = (x0 + hw, y0 + hh);
        // The distance from the shape's edge: negative inside.
        let edge = |px: f32, py: f32| {
            let qx = (px - cx).abs() - (hw - r);
            let qy = (py - cy).abs() - (hh - r);
            qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
        };
        // Pixels a whole pixel further in than the outline are solid (or
        // empty, for an outline): only the edges need the distance.
        let deep = r + ring + 1.0;
        let (xa, xb) = ((x0 + deep - 0.5).ceil() as i32, (x1 - deep - 0.5).floor() as i32 + 1);
        for y in y0.floor() as i32..y1.ceil() as i32 {
            let py = y as f32 + 0.5;
            let inner = py >= y0 + ring + 1.0 && py <= y1 - ring - 1.0 && xa < xb;
            if inner && ring <= 0.0 && y >= 0 && y < self.height as i32 {
                let (a, b) = (xa.max(0) as u32, xb.max(0) as u32);
                self.fill_rect(a, y as u32, b, y as u32 + 1, col);
            }
            for x in x0.floor() as i32..x1.ceil() as i32 {
                if inner && x >= xa && x < xb {
                    continue;
                }
                let d = edge(x as f32 + 0.5, py);
                let mut cover = (0.5 - d).clamp(0.0, 1.0);
                if ring > 0.0 {
                    cover -= (0.5 - d - ring).clamp(0.0, 1.0);
                }
                self.blend(x, y, col, cover);
            }
        }
    }

    pub fn fill_round(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, r: i32, col: Rgb) {
        self.round((x0 as f32, y0 as f32, x1 as f32, y1 as f32), r as f32, 0.0, col);
    }

    pub fn stroke_round(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, r: i32, thick: i32, col: Rgb) {
        self.round((x0 as f32, y0 as f32, x1 as f32, y1 as f32), r as f32, thick.max(1) as f32, col);
    }

    /// A round dot `d` across centred on `cx`, `cy`.
    pub fn dot(&mut self, cx: f32, cy: f32, d: f32, col: Rgb) {
        self.pill(cx, cy, d, d, col);
    }

    /// A pill `w` by `h` (round ends) centred on `cx`, `cy`.
    pub fn pill(&mut self, cx: f32, cy: f32, w: f32, h: f32, col: Rgb) {
        self.round((cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0), h.min(w) / 2.0, 0.0, col);
    }

    /// A triangle with soft edges (four by four samples a pixel).
    pub fn triangle(&mut self, p: [(f32, f32); 3], col: Rgb) {
        let side = |a: (f32, f32), b: (f32, f32), x: f32, y: f32| (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
        let turn = side(p[0], p[1], p[2].0, p[2].1).signum();
        let x0 = p.iter().map(|q| q.0).fold(f32::MAX, f32::min).floor() as i32;
        let x1 = p.iter().map(|q| q.0).fold(f32::MIN, f32::max).ceil() as i32;
        let y0 = p.iter().map(|q| q.1).fold(f32::MAX, f32::min).floor() as i32;
        let y1 = p.iter().map(|q| q.1).fold(f32::MIN, f32::max).ceil() as i32;
        for y in y0..y1 {
            for x in x0..x1 {
                let mut inside = 0;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let (fx, fy) = (x as f32 + (sx as f32 + 0.5) / 4.0, y as f32 + (sy as f32 + 0.5) / 4.0);
                        if (0..3).all(|k| side(p[k], p[(k + 1) % 3], fx, fy) * turn >= 0.0) {
                            inside += 1;
                        }
                    }
                }
                self.blend(x, y, col, inside as f32 / 16.0);
            }
        }
    }

    /// The outline of a card `w` by `h` with corners of radius `r`, `line`
    /// thick along the corners too, and a neon edge `bar` high along its top,
    /// pink to cyan; drawn over what is there.
    pub fn card(&mut self, (w, h): (u32, u32), r: u32, line: u32, bar: u32) {
        let r = r.min(h / 2);
        for y in 0..h {
            let i = inset(y, h, r);
            let edge = if y < r {
                inset(y.saturating_sub(1), h, r).max(i + line)
            } else if y >= h - r {
                inset((y + 1).min(h - 1), h, r).max(i + line)
            } else {
                i + line
            };
            if y < line || y >= h - line {
                self.fill_rect(i, y, w - i, y + 1, theme::BORDER);
            } else {
                self.fill_rect(i, y, edge.min(w / 2), y + 1, theme::BORDER);
                self.fill_rect(w.saturating_sub(edge).max(w / 2), y, w - i, y + 1, theme::BORDER);
            }
        }
        for y in 0..bar.min(h) {
            let i = inset(y, h, r);
            let span = (w - 2 * i).max(1) as f32;
            for x in i..w - i {
                self.fill_rect(x, y, x + 1, y + 1, mix(theme::PINK, theme::CYAN, (x - i) as f32 / span));
            }
        }
    }

    pub fn pack(&self, format: DXGI_FORMAT, pitch: usize) -> Option<Vec<u8>> {
        self.pack_into(format, pitch, Vec::new())
    }

    /// [`Canvas::pack`] into `out`, a buffer from before: a large one made
    /// new costs more than the packing (Windows hands it over page by page).
    pub fn pack_into(&self, format: DXGI_FORMAT, pitch: usize, mut out: Vec<u8>) -> Option<Vec<u8>> {
        unsafe { GdiFlush() };
        let w = self.width as usize;
        let h = self.height as usize;
        let src = unsafe { std::slice::from_raw_parts(self.bits, w * h * 4) };
        out.clear();
        out.resize(pitch * h, 0);
        match format {
            // A row copied whole, then put right: much faster than a pixel at
            // a time.
            DXGI_FORMAT_B8G8R8A8_UNORM => {
                for (s, d) in src.chunks_exact(w * 4).zip(out.chunks_exact_mut(pitch)) {
                    let d = &mut d[..w * 4];
                    d.copy_from_slice(s);
                    for px in d.chunks_exact_mut(4) {
                        px[3] = 0xFF;
                    }
                }
            }
            DXGI_FORMAT_R8G8B8A8_UNORM => {
                for (s, d) in src.chunks_exact(w * 4).zip(out.chunks_exact_mut(pitch)) {
                    let d = &mut d[..w * 4];
                    d.copy_from_slice(s);
                    for px in d.chunks_exact_mut(4) {
                        px.swap(0, 2);
                        px[3] = 0xFF;
                    }
                }
            }
            DXGI_FORMAT_R10G10B10A2_UNORM => {
                for y in 0..h {
                    let srow = y * w * 4;
                    let drow = y * pitch;
                    for x in 0..w {
                        let s = srow + x * 4;
                        let r10 = (u32::from(src[s + 2]) * 1023 + 127) / 255;
                        let g10 = (u32::from(src[s + 1]) * 1023 + 127) / 255;
                        let b10 = (u32::from(src[s]) * 1023 + 127) / 255;
                        let packed = r10 | (g10 << 10) | (b10 << 20) | (3u32 << 30);
                        let d = drow + x * 4;
                        out[d..d + 4].copy_from_slice(&packed.to_le_bytes());
                    }
                }
            }
            DXGI_FORMAT_R16G16B16A16_FLOAT => {
                for y in 0..h {
                    let srow = y * w * 4;
                    let drow = y * pitch;
                    for x in 0..w {
                        let s = srow + x * 4;
                        let r = f32_to_f16(srgb_to_lin(src[s + 2]));
                        let g = f32_to_f16(srgb_to_lin(src[s + 1]));
                        let b = f32_to_f16(srgb_to_lin(src[s]));
                        let d = drow + x * 8;
                        out[d..d + 2].copy_from_slice(&r.to_le_bytes());
                        out[d + 2..d + 4].copy_from_slice(&g.to_le_bytes());
                        out[d + 4..d + 6].copy_from_slice(&b.to_le_bytes());
                        out[d + 6..d + 8].copy_from_slice(&0x3C00u16.to_le_bytes());
                    }
                }
            }
            _ => return None,
        }
        Some(out)
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            for (.., font) in self.fonts.drain(..) {
                DeleteObject(font);
            }
            SelectObject(self.hdc, self.old_bmp);
            DeleteObject(self.bmp);
            DeleteDC(self.hdc);
        }
    }
}

/// `a` moved toward `b` by `t` (0 to 1).
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// How far row `y` of a card `h` rows high with corners of radius `r`
/// starts in from its sides.
pub fn inset(y: u32, h: u32, r: u32) -> u32 {
    let into = if y < r {
        r - y
    } else if y >= h.saturating_sub(r) {
        y + 1 - h.saturating_sub(r)
    } else {
        return 0;
    };
    let dy = into as f32 - 0.5;
    let rf = r as f32;
    (rf - (rf * rf - dy * dy).max(0.0).sqrt()).round() as u32
}

/// A card `w` by `h` with corners of radius `r` as rows to copy, `(top,
/// bottom, left, right)`: one per row of its corners and one for the
/// straight part between them.
pub fn card_rows(r: u32, (w, h): (u32, u32)) -> Vec<(u32, u32, u32, u32)> {
    let r = r.min(h / 2);
    let mut out = Vec::with_capacity(2 * r as usize + 1);
    for y in 0..r {
        let i = inset(y, h, r).min(w / 2);
        out.push((y, y + 1, i, w - i));
    }
    if h > 2 * r {
        out.push((r, h - r, 0, w));
    }
    for y in h - r..h {
        let i = inset(y, h, r).min(w / 2);
        out.push((y, y + 1, i, w - i));
    }
    out
}

#[inline]
fn srgb_to_lin(c: u8) -> f32 {
    let x = f32::from(c) / 255.0;
    x * x
}

#[inline]
fn f32_to_f16(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    let mant = bits & 0x007F_FFFF;
    if exp <= 0 {
        sign
    } else if exp >= 31 {
        sign | 0x7C00
    } else {
        sign | ((exp as u16) << 10) | ((mant >> 13) as u16)
    }
}
