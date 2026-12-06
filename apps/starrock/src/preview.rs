//! `StarRock.exe --preview <folder>`: the launcher's screens drawn by its
//! own code in the states worth looking at, at 100 % and 200 % (scales 117
//! and 234), as PNG files in the folder, without a window. The states are
//! made the way the window makes them: a launcher folder laid out in the
//! preview folder (empty stand-ins for the engine's files), a stand-in
//! game, its settings file there too; nothing is started.

use std::path::{Path, PathBuf};

use starrock_gpu::ui::menu::{self, Spot};

use crate::app::{App, Button, Notice, Target};
use crate::places::{GAME_EXE, Places};

/// Stand-in files for preview screens and launcher tests. Never used to run a game.
pub fn stand_in_shaders(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut container = [0u8; 32];
    container[..4].copy_from_slice(b"DXBC");
    for name in crate::shaders::names() {
        std::fs::write(dir.join(name), if name.ends_with(".dxil") { &container[..] } else { &[] })?;
    }
    Ok(())
}

/// Writes every preview into `dir`.
pub fn write_all(dir: &Path) -> Result<(), String> {
    let err = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(dir).map_err(err)?;
    let work = dir.join("stand-ins");
    let _ = std::fs::remove_dir_all(&work);
    // A launcher folder with everything, and one with no shaders or bindings.
    let full = work.join("StarRock");
    let part = work.join("StarRock missing");
    for home in [&full, &part] {
        std::fs::create_dir_all(home.join("D3D12")).map_err(err)?;
        std::fs::write(home.join("starrock-engine.exe"), b"").map_err(err)?;
        std::fs::write(home.join("D3D12").join("D3D12Core.dll"), b"").map_err(err)?;
    }
    stand_in_shaders(&full.join("shader-replace")).map_err(err)?;
    std::fs::write(full.join("bindings.ini"), b"").map_err(err)?;
    let folder = work.join("Games").join("Xbox Series X dumps").join("The Game (Scarlett master build)");
    std::fs::create_dir_all(&folder).map_err(err)?;
    let game = folder.join(GAME_EXE);
    std::fs::write(&game, b"").map_err(err)?;

    let user = work.join("user");
    let make = |home: &Path, game: Option<&PathBuf>| {
        let places = Places { home: home.to_owned(), user: Some(user.clone()) };
        let mut app = App::new(places, Box::new(|_| None));
        app.game = game.cloned();
        app.recheck();
        app
    };
    for pct in [117, 234] {
        let (w, h) = menu::size(pct);
        let size = (w, h, pct);
        let shoot = |name: &str, app: &mut App| -> Result<(), String> {
            app.size = size;
            let c = crate::home::render(app, w, h, pct).ok_or("no canvas")?;
            let px = c
                .pack(windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, (w * 4) as usize)
                .ok_or("not packed")?;
            write_png(&dir.join(format!("{name}-{pct}.png")), &px, w, h).map_err(err)
        };
        // HOME ready, the mouse on LAUNCH.
        let mut app = make(&full, Some(&game));
        app.size = size;
        point_at(&mut app, Target::Button(Button::Launch));
        shoot("home-ready", &mut app)?;
        // HOME with checks failed.
        let mut app = make(&part, Some(&game));
        shoot("home-check-failed", &mut app)?;
        // The first run, its button focused by the keys.
        let mut app = make(&full, None);
        app.keys = true;
        shoot("home-first-run", &mut app)?;
        // StarRock.exe alone, nothing beside it, no game: every problem.
        let mut app = make(&work.join("alone"), None);
        shoot("home-nothing-beside", &mut app)?;
        // A folder without the game picked.
        let mut app = make(&full, None);
        app.notice = Some(Notice::NoGame);
        shoot("home-no-game-in-folder", &mut app)?;
        // After a crash: the log's last word.
        let mut app = make(&full, Some(&game));
        app.log_exists = true;
        app.notice = Some(Notice::Stopped(Some(
            "Error: no replacement shaders: none of these folders exists: C:\\StarRock\\shader-replace, C:\\shader-replace (STARROCK_SHADER_REPLACE=<folder> names another)".to_owned(),
        )));
        shoot("home-after-crash", &mut app)?;
        // While the game runs, the mouse on SETTINGS (which says why not).
        let mut app = make(&full, Some(&game));
        app.running = true;
        app.size = size;
        point_at(&mut app, Target::Button(Button::Settings));
        shoot("home-running", &mut app)?;
        // SETTINGS: DISPLAY, the mouse on the second row's right arrow.
        let mut app = make(&full, Some(&game));
        app.size = size;
        app.press(Button::Settings);
        point_at(&mut app, Target::Menu(Spot::More(1)));
        shoot("settings-display", &mut app)?;
        // SETTINGS: GAME QUALITY scrolled, the mouse on another tab.
        app.mouse_leave();
        app.key(windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_Q, false);
        app.wheel(-4);
        point_at(&mut app, Target::Menu(Spot::Tab(1)));
        shoot("settings-game-quality", &mut app)?;
        // The BACK button pointed at.
        point_at(&mut app, Target::Menu(Spot::Back));
        shoot("settings-back-hover", &mut app)?;
    }
    let _ = std::fs::remove_dir_all(&work);
    Ok(())
}

/// The mouse moved onto `t`, as the window would move it.
fn point_at(app: &mut App, t: Target) {
    let (w, h, pct) = app.size;
    let rect = match t {
        Target::Button(b) => crate::home::layout(app, w, h, pct).buttons.iter().find(|(x, _)| *x == b).map(|(_, r)| *r),
        Target::Menu(s) => app.view().and_then(|v| menu::spots(&v, w, h, pct).into_iter().find(|(x, _)| *x == s).map(|(_, r)| r)),
    };
    if let Some(r) = rect {
        app.mouse_move((r[0] + r[2]) / 2, (r[1] + r[3]) / 2);
    }
}

/// `px` (B8G8R8A8, rows `w` texels apart) as an RGB PNG at `path`.
fn write_png(path: &Path, px: &[u8], w: u32, h: u32) -> std::io::Result<()> {
    let mut raw = Vec::with_capacity((w as usize * 3 + 1) * h as usize);
    for row in px.chunks_exact(w as usize * 4).take(h as usize) {
        raw.push(0);
        for p in row.chunks_exact(4) {
            raw.extend_from_slice(&[p[2], p[1], p[0]]);
        }
    }
    let mut packed = vec![0u8; zlib_rs::compress_bound(raw.len())];
    let (z, _) = zlib_rs::compress_slice(&mut packed, &raw, zlib_rs::DeflateConfig::default());
    let mut f = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut head = Vec::new();
    head.extend_from_slice(&w.to_be_bytes());
    head.extend_from_slice(&h.to_be_bytes());
    head.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut f, b"IHDR", &head);
    chunk(&mut f, b"IDAT", z);
    chunk(&mut f, b"IEND", &[]);
    std::fs::write(path, f)
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    #[test]
    fn crc_is_pngs() {
        assert_eq!(super::crc32(b"IEND"), 0xAE42_6082);
    }
}
