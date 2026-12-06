//! Locate and validate a player's existing replacement shaders.
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::places::Places;

const MANIFEST: &str = include_str!("../../../scripts/release/shader-set.sha256");
const SETTING: &str = "shader-folder.txt";

pub fn names() -> impl Iterator<Item = &'static str> {
    MANIFEST.lines().map(|line| line.split_once(',').expect("shader manifest entry").1)
}

fn complete(dir: &Path) -> bool {
    names().all(|name| {
        let path = dir.join(name);
        if !name.ends_with(".dxil") {
            return path.is_file();
        }
        let Ok(mut file) = fs::File::open(path) else { return false };
        let mut magic = [0; 4];
        file.metadata().is_ok_and(|m| m.len() >= 32)
            && file.read_exact(&mut magic).is_ok() && &magic == b"DXBC"
    })
}

pub fn find(base: &Path) -> Option<PathBuf> {
    ["", "shader-replace", "bin/shader-replace", "target/shader-replace"].into_iter()
        .map(|sub| if sub.is_empty() { base.to_owned() } else { base.join(sub) })
        .find(|path| complete(path))
}

fn remembered(dir: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(dir.join(SETTING)).ok()?;
    let path = text.trim_start_matches('\u{feff}').trim();
    if path.is_empty() { return None }
    find(Path::new(path))
}

pub fn resolve(places: &Places, game: Option<&Path>, env: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let saved = || places.user.as_deref().and_then(remembered);
    if let Some(named) = env("STARROCK_SHADER_REPLACE").filter(|p| !p.is_empty()) {
        return find(Path::new(&named)).or_else(saved);
    }
    saved()
        .or_else(|| find(&places.home))
        .or_else(|| remembered(&places.home))
        .or_else(|| places.shaders().filter(|dir| complete(dir)))
        .or_else(|| game.and_then(Path::parent).and_then(find))
}

pub fn remember(places: &Places, dir: &Path) -> io::Result<()> {
    let user = places.user.as_ref().ok_or_else(|| io::Error::other("Windows user folder unavailable"))?;
    fs::create_dir_all(user)?;
    fs::write(user.join(SETTING), dir.to_string_lossy().as_bytes())
}
