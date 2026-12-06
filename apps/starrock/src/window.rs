//! The window: one, not resizable, its size the menu card's at the scale of
//! the monitor it is on (117 at 100 %, as the menu over a 1080-row game;
//! more on a large screen), made smaller where the screen is, centred; a dark title bar in our
//! colours. The picture is drawn on the canvas when something changed and
//! copied to the window as it is painted; nothing runs between messages
//! but a timer of half a second while the game runs, to see it end.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Child;

use starrock_gpu::ui::canvas::{Rgb, theme};
use starrock_gpu::ui::menu;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::app::{App, Do, Reply};
use crate::places::Places;

const STYLE: WINDOW_STYLE = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
const WM_MOUSELEAVE: u32 = 0x02A3;
/// The timer that looks at the game while it runs.
const WATCH: usize = 1;

struct Ui {
    app: App,
    hwnd: HWND,
    /// The picture drawn last, as the window's pixels; `None`: draw anew.
    pixels: Option<Vec<u8>>,
    game: Option<Child>,
    /// The window is told when the mouse leaves it.
    tracking: bool,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

/// `f` on the launcher's state; nothing while it is in use (a dialog's
/// messages come in while the dialog is open).
fn with<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|ui| ui.try_borrow_mut().ok().and_then(|mut ui| ui.as_mut().map(f)))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn wide_path(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn colorref((r, g, b): Rgb) -> u32 {
    u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16)
}

/// The scale for a monitor of `dpi` and the window's outer size, made
/// smaller until it fits `work` (the monitor less the taskbar).
fn fit(dpi: u32, work: &RECT) -> (u32, i32, i32) {
    let (ww, wh) = (work.right - work.left, work.bottom - work.top);
    // The monitor's scale, and on a large screen at a small scale (a 4K
    // one at 100 %) large enough to take about half its height.
    let mut pct = ((117 * dpi + 48) / 96).max(117 * wh.max(0) as u32 / 1500);
    loop {
        let (w, h) = menu::size(pct);
        let mut r = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
        // SAFETY: a plain query on our rectangle.
        unsafe { AdjustWindowRectExForDpi(&mut r, STYLE, 0, 0, dpi) };
        let (ow, oh) = (r.right - r.left, r.bottom - r.top);
        if (ow <= ww && oh <= wh) || pct <= 60 {
            return (pct, ow, oh);
        }
        pct -= 1;
    }
}

/// The monitor at `pt`: its scale and its work area.
fn monitor(pt: POINT) -> (u32, RECT) {
    // SAFETY: plain queries.
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let (mut dx, mut dy) = (96, 96);
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) < 0 {
            dx = 96;
        }
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..std::mem::zeroed() };
        GetMonitorInfoW(mon, &mut mi);
        (dx, mi.rcWork)
    }
}

/// Opens the window and answers it until it closes: the process's exit
/// code.
pub fn run() -> i32 {
    // SAFETY: the window's set-up and message loop on this thread.
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
            SetProcessDPIAware();
        }
        // The folder picker is a COM object.
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let instance = GetModuleHandleW(std::ptr::null());
        let class = wide("StarRock");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hIcon: LoadIconW(instance, 1 as _),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        let (dpi, work) = monitor(pt);
        let (pct, ow, oh) = fit(dpi, &work);
        let x = work.left + ((work.right - work.left) - ow).max(0) / 2;
        let y = work.top + ((work.bottom - work.top) - oh).max(0) / 2;
        let title = wide("StarRock");
        let hwnd = CreateWindowExW(
            WS_EX_ACCEPTFILES,
            class.as_ptr(),
            title.as_ptr(),
            STYLE,
            x,
            y,
            ow,
            oh,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return 1;
        }
        dark_title(hwnd);
        DragAcceptFiles(hwnd, 1);
        let mut app = App::new(Places::find(), Box::new(|k: &str| std::env::var_os(k)));
        let (w, h) = menu::size(pct);
        app.size = (w, h, pct);
        UI.with(|ui| *ui.borrow_mut() = Some(Ui { app, hwnd, pixels: None, game: None, tracking: false }));
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        msg.wParam as i32
    }
}

/// A dark title bar (Windows 10 2004 on), in our colours where Windows 11
/// takes them.
fn dark_title(hwnd: HWND) {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
    let set = |attr: i32, value: u32| {
        // SAFETY: a u32 the size given; an attribute Windows does not know
        // is refused.
        unsafe { DwmSetWindowAttribute(hwnd, attr as u32, (&raw const value).cast(), 4) };
    };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    set(DWMWA_CAPTION_COLOR, colorref(theme::BG));
    set(DWMWA_TEXT_COLOR, colorref(theme::TEXT));
}

fn invalidate(hwnd: HWND) {
    // SAFETY: our window.
    unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
}

/// What a reply asks: drawn again, and then what is to be done, outside
/// the state's borrow (a dialog answers messages while it is open).
fn answer(hwnd: HWND, reply: Option<Reply>) {
    let Some(reply) = reply else { return };
    if reply.redraw {
        with(|ui| ui.pixels = None);
        invalidate(hwnd);
    }
    if let Some(d) = reply.then {
        act(hwnd, d);
    }
}

fn act(hwnd: HWND, d: Do) {
    match d {
        Do::PickFolder | Do::PickFile | Do::PickShaders => {
            let start = with(|ui| ui.app.game.as_ref().and_then(|g| g.parent()).map(Path::to_owned)).flatten();
            if let Some(path) = pick(hwnd, d, start.as_deref()) {
                answer(hwnd, with(|ui| if d == Do::PickShaders { ui.app.picked_shaders(path) } else { ui.app.picked(path) }));
            }
        }
        Do::ConfirmScan => {
            let title = wide("Start optional pipeline scan?");
            let warning = wide("You can play with the stutter fix already enabled.\n\nScanning checks for additional slow pipelines on your GPU. It can take an hour or more. Keep the launcher open and the game closed until it finishes.\n\nSelect OK to start the scan.");
            // SAFETY: hwnd owns the modal dialog and both strings live until it closes.
            let choice = unsafe {
                MessageBoxW(hwnd, warning.as_ptr(), title.as_ptr(), MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2)
            };
            if choice == IDOK {
                act(hwnd, Do::Scan);
            }
        }
        Do::Launch | Do::Scan => {
            let reply = with(|ui| {
                let app = &mut ui.app;
                let Some(game) = app.game_found().cloned() else { return Reply::default() };
                app.recheck();
                if app.disabled(if d == Do::Scan { crate::app::Button::Scan } else { crate::app::Button::Launch }).is_some() {
                    return Reply { redraw: true, then: None };
                }
                let make_plan = if d == Do::Scan { crate::launch::scan_plan } else { crate::launch::plan };
                let started = make_plan(&app.places, &game, &*app.user_env).and_then(|plan| {
                    crate::launch::start(&plan).map_err(|e| format!("STARROCK COULD NOT START starrock-engine.exe: {e}"))
                });
                match started {
                    Ok(child) => {
                        ui.game = Some(child);
                        // SAFETY: our window.
                        unsafe { SetTimer(ui.hwnd, WATCH, 500, None) };
                        if d == Do::Scan { app.scan_started(Ok(())) } else { app.started(Ok(())) }
                    }
                    Err(why) if d == Do::Scan => app.scan_started(Err(why)),
                    Err(why) => app.started(Err(why)),
                }
            });
            let running = with(|ui| ui.game.is_some()).unwrap_or(false);
            answer(hwnd, reply);
            if running && d == Do::Launch {
                // Out of the way while the game runs; back when it ends.
                // SAFETY: our window.
                unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
            }
        }
        Do::OpenLog => {
            if let Some(log) = with(|ui| ui.app.shown_log()).flatten() {
                open(hwnd, &log);
            }
        }
        Do::OpenSaves => {
            if let Some(data) = with(|ui| ui.app.places.data(&*ui.app.user_env)).flatten() {
                let _ = std::fs::create_dir_all(&data);
                open(hwnd, &data);
            }
        }
    }
}

/// `path` opened as Explorer opens it: a folder in a window of its own, the
/// log in what reads text.
fn open(hwnd: HWND, path: &Path) {
    let (verb, file) = (wide("open"), wide_path(path));
    // SAFETY: strings that outlive the call.
    unsafe { ShellExecuteW(hwnd, verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
}

/// Windows' own picker: of a folder, or of the game's program; `None` if
/// the user chose nothing.
fn pick(hwnd: HWND, kind: Do, start: Option<&Path>) -> Option<PathBuf> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;
    use windows::core::{HSTRING, w};
    // SAFETY: COM calls on this thread, which initialised COM; the strings
    // outlive the calls; the name is freed as the dialog asks.
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut options = dialog.GetOptions().ok()? | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
        if kind != Do::PickFile {
            options |= FOS_PICKFOLDERS;
            dialog.SetTitle(if kind == Do::PickShaders { w!("Choose your shader-replace folder or its installation") } else { w!("Choose your game folder") }).ok()?;
            dialog.SetOkButtonLabel(w!("Use this folder")).ok()?;
        } else {
            options |= FOS_FILEMUSTEXIST;
            let types = [
                COMDLG_FILTERSPEC { pszName: w!("The game (game_scarlett_master.exe)"), pszSpec: w!("game_scarlett_master.exe") },
                COMDLG_FILTERSPEC { pszName: w!("Programs (*.exe)"), pszSpec: w!("*.exe") },
            ];
            dialog.SetFileTypes(&types).ok()?;
            dialog.SetTitle(w!("Pick the game file")).ok()?;
        }
        dialog.SetOptions(options).ok()?;
        if let Some(start) = start.filter(|s| s.is_dir())
            && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(start), None)
        {
            let _ = dialog.SetFolder(&item);
        }
        dialog.Show(Some(windows::Win32::Foundation::HWND(hwnd))).ok()?;
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path.map(PathBuf::from)
    }
}

/// The game, looked at on the timer: when it has ended, what it ended with,
/// and the window back.
fn watch(hwnd: HWND) {
    let reply = with(|ui| {
        let ended = match ui.game.as_mut()?.try_wait() {
            Ok(None) => return None,
            Ok(Some(status)) => status.code(),
            Err(_) => None,
        };
        ui.game = None;
        // SAFETY: our window and timer.
        unsafe { KillTimer(ui.hwnd, WATCH) };
        Some(if ui.app.scanning { ui.app.scan_ended(ended) } else { ui.app.ended(ended) })
    })
    .flatten();
    if reply.is_some() {
        // SAFETY: our window.
        unsafe {
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
        answer(hwnd, reply);
    }
}

fn paint(hwnd: HWND) {
    // SAFETY: the window's paint, begun and ended here; the pixels outlive
    // the copy and hold `w` x `h` of them.
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        with(|ui| {
            let (w, h, pct) = ui.app.size;
            if ui.pixels.is_none() {
                ui.pixels = crate::home::render(&ui.app, w, h, pct).and_then(|c| {
                    c.pack(windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, (w * 4) as usize)
                });
            }
            if let Some(px) = &ui.pixels {
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w as i32,
                        biHeight: -(h as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                SetDIBitsToDevice(hdc, 0, 0, w, h, 0, 0, 0, h, px.as_ptr().cast(), &bmi, DIB_RGB_COLORS);
            }
        });
        EndPaint(hwnd, &ps);
    }
}

/// The scale and size for `dpi`, the window moved to `at`'s corner.
fn rescale(hwnd: HWND, dpi: u32, at: &RECT) {
    let (_, work) = monitor(POINT { x: (at.left + at.right) / 2, y: (at.top + at.bottom) / 2 });
    let (pct, ow, oh) = fit(dpi, &work);
    with(|ui| {
        let (w, h) = menu::size(pct);
        ui.app.size = (w, h, pct);
        ui.pixels = None;
    });
    // SAFETY: our window.
    unsafe { SetWindowPos(hwnd, std::ptr::null_mut(), at.left, at.top, ow, oh, SWP_NOZORDER | SWP_NOACTIVATE) };
    invalidate(hwnd);
}

fn xy(lp: LPARAM) -> (i32, i32) {
    (i32::from((lp & 0xFFFF) as u16 as i16), i32::from(((lp >> 16) & 0xFFFF) as u16 as i16))
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => paint(hwnd),
        WM_ERASEBKGND => return 1,
        WM_MOUSEMOVE => {
            let (x, y) = xy(lp);
            let reply = with(|ui| {
                if !ui.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    // SAFETY: our window.
                    ui.tracking = unsafe { TrackMouseEvent(&mut t) } != 0;
                }
                ui.app.mouse_move(x, y)
            });
            answer(hwnd, reply);
        }
        WM_MOUSELEAVE => {
            let reply = with(|ui| {
                ui.tracking = false;
                ui.app.mouse_leave()
            });
            answer(hwnd, reply);
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = xy(lp);
            // SAFETY: our window: the let-go comes here even off it.
            unsafe { SetCapture(hwnd) };
            answer(hwnd, with(|ui| ui.app.mouse_down(x, y)));
        }
        WM_LBUTTONUP => {
            let (x, y) = xy(lp);
            // SAFETY: as above.
            unsafe { ReleaseCapture() };
            answer(hwnd, with(|ui| ui.app.mouse_up(x, y)));
        }
        WM_MOUSEWHEEL => {
            let delta = i32::from(((wp >> 16) & 0xFFFF) as u16 as i16);
            let notches = if delta.abs() < 120 { delta.signum() } else { delta / 120 };
            answer(hwnd, with(|ui| ui.app.wheel(notches)));
        }
        WM_KEYDOWN => {
            // SAFETY: a plain query.
            let shift = unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0;
            answer(hwnd, with(|ui| ui.app.key(wp as u16, shift)));
        }
        WM_SETCURSOR if (lp & 0xFFFF) as u32 == HTCLIENT => {
            let hand = with(|ui| ui.app.hover.is_some_and(|t| ui.app.live(t))).unwrap_or(false);
            // SAFETY: the system's cursors.
            unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), if hand { IDC_HAND } else { IDC_ARROW })) };
            return 1;
        }
        WM_TIMER if wp == WATCH => watch(hwnd),
        WM_DROPFILES => {
            let drop = wp as HDROP;
            let mut buf = [0u16; 1024];
            // SAFETY: the dropped files' handle, read once and let go.
            let n = unsafe {
                let n = DragQueryFileW(drop, 0, buf.as_mut_ptr(), buf.len() as u32);
                DragFinish(drop);
                n as usize
            };
            if n > 0 {
                let path = PathBuf::from(String::from_utf16_lossy(&buf[..n.min(buf.len())]));
                answer(hwnd, with(|ui| ui.app.picked(path)));
            }
        }
        WM_DPICHANGED => {
            let dpi = (wp & 0xFFFF) as u32;
            // SAFETY: the suggested rectangle Windows passes with it.
            let at = unsafe { *(lp as *const RECT) };
            rescale(hwnd, dpi, &at);
        }
        WM_DESTROY => {
            with(|ui| {
                if ui.app.scanning {
                    if let Some(mut scan) = ui.game.take() {
                        let _ = scan.kill();
                        let _ = scan.wait();
                    }
                }
            });
            // SAFETY: ends the message loop.
            unsafe { PostQuitMessage(0) };
        }
        // SAFETY: the default for everything else.
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    0
}
