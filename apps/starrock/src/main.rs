//! `StarRock.exe`: the window that starts the game. It finds the game's
//! folder (asked for once, kept in `%LOCALAPPDATA%\StarRock\launcher.ini`),
//! checks what the engine needs beside it, starts `starrock-engine.exe` with what
//! the start script gave it, and shows the game's settings in the same menu
//! as F1 in the game, over the same file.
//!
//! `StarRock.exe --preview <folder>` writes its screens as pictures and
//! opens no window.

// A program with a window and no console.
#![windows_subsystem = "windows"]
// The program's name, StarRock, is the crate's name too.
#![allow(non_snake_case)]

mod app;
mod checks;
mod home;
mod launch;
mod places;
mod preview;
mod shaders;
mod window;

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--preview") {
        let dir = args.get(1).map_or_else(|| std::path::PathBuf::from("preview"), std::path::PathBuf::from);
        if let Err(e) = preview::write_all(&dir) {
            let _ = std::fs::write(dir.join("preview-error.txt"), e);
            std::process::exit(1);
        }
        return;
    }
    std::process::exit(window::run());
}
