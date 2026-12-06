//! Where everything is: the launcher's own folder and what sits beside it,
//! the user's folder for the engine's caches, saves and log, the launcher's
//! own file, and the game in a folder the user picked.
//!
//! Packaged engines and their runtime live in bin. Older flat packages and
//! the build tree still resolve their original paths.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The game's program, in the folder the user picks.
pub const GAME_EXE: &str = "game_scarlett_master.exe";

/// The launcher's folders.
#[derive(Clone, Debug)]
pub struct Places {
    /// The launcher's own folder, where `starrock-engine.exe` sits.
    pub home: PathBuf,
    /// `%LOCALAPPDATA%\StarRock`: the caches, the saves, the log and
    /// the launcher's own file; `None` without `LOCALAPPDATA`.
    pub user: Option<PathBuf>,
}

impl Places {
    /// The running launcher's.
    pub fn find() -> Places {
        let exe = std::env::current_exe().unwrap_or_default();
        let home = exe.parent().map_or_else(|| PathBuf::from("."), Path::to_owned);
        let user = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(|v| PathBuf::from(v).join("StarRock"));
        Places { home, user }
    }

    /// The engine.
    pub fn engine(&self) -> PathBuf {
        let packaged = self.home.join("bin").join("starrock-engine.exe");
        if packaged.is_file() { packaged } else { self.home.join("starrock-engine.exe") }
    }

    /// The graphics runtime the engine loads from beside itself
    /// (`apps/engine` `agility.rs`).
    pub fn graphics(&self) -> PathBuf {
        self.engine().with_file_name("D3D12").join("D3D12Core.dll")
    }

    /// `name` beside the launcher, else one or two folders up: the first
    /// of them that exists.
    pub fn near(&self, name: &str) -> Option<PathBuf> {
        let up1 = self.home.parent();
        let up2 = up1.and_then(Path::parent);
        [Some(self.home.as_path()), up1, up2].into_iter().flatten().map(|d| d.join(name)).find(|p| p.exists())
    }

    /// The folder of the replacement shaders.
    pub fn shaders(&self) -> Option<PathBuf> {
        self.near("shader-replace").filter(|p| p.is_dir())
    }

    /// The mouse and keyboard's bindings.
    pub fn bindings(&self) -> Option<PathBuf> {
        self.near("bindings.ini").filter(|p| p.is_file())
    }

    /// The file the engine's output goes to.
    pub fn log(&self) -> Option<PathBuf> {
        self.user.as_ref().map(|u| u.join("last-run.log"))
    }

    pub fn scan_log(&self) -> Option<PathBuf> {
        self.user.as_ref().map(|u| u.join("pipeline-scan.log"))
    }

    pub fn pipeline_history(&self, env: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
        let cache = env("STARROCK_CACHE_DIR").filter(|p| !p.is_empty()).map(PathBuf::from)
            .or_else(|| self.user.as_ref().map(|u| u.join("cache")))?;
        Some(cache.join("pipelines").join("created-pipelines.bin"))
    }

    /// The launcher's own file: the game it starts.
    pub fn own_file(&self) -> Option<PathBuf> {
        self.user.as_ref().map(|u| u.join("launcher.ini"))
    }

    /// Where the engine keeps the saves and the settings: `STARROCK_DATA_DIR`
    /// as the game will be given it ([`crate::launch::plan`]).
    pub fn data(&self, user_env: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
        match user_env("STARROCK_DATA_DIR").filter(|v| !v.is_empty()) {
            Some(v) => Some(PathBuf::from(v)),
            None => self.user.as_ref().map(|u| u.join("data")),
        }
    }
}

/// The game in what the user picked or dropped: the game's program itself,
/// or a folder that holds it, or holds a folder that does.
pub fn find_game(picked: &Path) -> Option<PathBuf> {
    if picked.is_file() {
        let name = picked.file_name()?.to_string_lossy();
        if name.eq_ignore_ascii_case(GAME_EXE) {
            return Some(picked.to_owned());
        }
        // Another file of the game's folder.
        return find_game(picked.parent()?);
    }
    let here = picked.join(GAME_EXE);
    if here.is_file() {
        return Some(here);
    }
    let mut inner: Vec<PathBuf> = std::fs::read_dir(picked)
        .ok()?
        .flatten()
        .map(|e| e.path().join(GAME_EXE))
        .filter(|p| p.is_file())
        .collect();
    inner.sort();
    inner.into_iter().next()
}

/// The settings file of the game at `game` under `data`: the folder of its
/// title id, read from its manifest the way `starrock-engine run` reads it
/// (`starrock_hle::runtime::Title`), id 0 without one, as the engine has it.
pub fn settings_file(data: &Path, game: &Path) -> PathBuf {
    use starrock_hle::runtime::Title;
    let folder = game.parent().unwrap_or(Path::new("."));
    let manifest = std::fs::read_to_string(folder.join("MicrosoftGame.config")).unwrap_or_default();
    let title = Title::from_manifest(&manifest);
    let storage = data.join(format!("{:08X}/storage", title.id));
    Title { storage, ..title }.settings_file()
}

/// The game's path in the launcher's file's text.
pub fn read_own(text: &str) -> Option<PathBuf> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "game" && !value.trim().is_empty()).then(|| PathBuf::from(value.trim()))
    })
}

/// The launcher's file's text for the game at `game`.
pub fn own_text(game: &Path) -> String {
    format!("; StarRock: the game it starts. Written by StarRock.\ngame = {}\n", game.display())
}

/// The game the launcher's file names, if it has one.
pub fn load_game(places: &Places) -> Option<PathBuf> {
    read_own(&std::fs::read_to_string(places.own_file()?).ok()?)
}

/// Keeps `game` in the launcher's file.
pub fn save_game(places: &Places, game: &Path) -> std::io::Result<()> {
    let file = places.own_file().ok_or_else(|| std::io::Error::other("LOCALAPPDATA is not set"))?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, own_text(game))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("starrock-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_game_is_found_in_its_folder_one_down_or_as_itself() {
        let dir = scratch("find");
        let inner = dir.join("Game Folder");
        std::fs::create_dir_all(&inner).unwrap();
        assert_eq!(find_game(&dir), None);
        let exe = inner.join("Game_Scarlett_Master.EXE");
        std::fs::write(&exe, b"MZ").unwrap();
        std::fs::write(inner.join("MicrosoftGame.config"), b"<Game/>").unwrap();
        // One folder down, by any case.
        let found = find_game(&dir).unwrap();
        assert!(found.to_string_lossy().eq_ignore_ascii_case(&inner.join(GAME_EXE).to_string_lossy()));
        assert!(find_game(&inner).is_some());
        assert!(find_game(&exe).is_some());
        // Another file of its folder finds it too; an empty folder does not.
        assert!(find_game(&inner.join("MicrosoftGame.config")).is_some());
        let empty = dir.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert_eq!(find_game(&empty), None);
        assert_eq!(find_game(&dir.join("not there")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_are_found_beside_or_up_to_two_folders_up() {
        let root = scratch("near");
        let home = root.join("target").join("release");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(root.join("target").join("shader-replace")).unwrap();
        std::fs::write(root.join("bindings.ini"), b"").unwrap();
        let places = Places { home: home.clone(), user: None };
        assert_eq!(places.shaders(), Some(root.join("target").join("shader-replace")));
        assert_eq!(places.bindings(), Some(root.join("bindings.ini")));
        // A shipped folder's own come first.
        std::fs::create_dir_all(home.join("shader-replace")).unwrap();
        std::fs::write(home.join("bindings.ini"), b"").unwrap();
        assert_eq!(places.shaders(), Some(home.join("shader-replace")));
        assert_eq!(places.bindings(), Some(home.join("bindings.ini")));
        assert_eq!(places.log(), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_settings_file_is_in_the_title_ids_folder() {
        let dir = scratch("title");
        let exe = dir.join(GAME_EXE);
        let data = PathBuf::from(r"C:\data");
        // No manifest: id 0, as the engine has it.
        assert_eq!(settings_file(&data, &exe), data.join("00000000/settings.ini"));
        std::fs::write(
            dir.join("MicrosoftGame.config"),
            "<?xml version=\"1.0\"?>\n<Game configVersion=\"1\">\n  <TitleId>6A3B19C2</TitleId>\n</Game>\n",
        )
        .unwrap();
        assert_eq!(settings_file(&data, &exe), data.join("6A3B19C2/settings.ini"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_data_folder_is_the_users_if_set() {
        let places = Places { home: PathBuf::from(r"C:\sr"), user: Some(PathBuf::from(r"C:\u\StarRock")) };
        assert_eq!(places.data(&|_| None), Some(PathBuf::from(r"C:\u\StarRock\data")));
        assert_eq!(places.data(&|_| Some(OsString::new())), Some(PathBuf::from(r"C:\u\StarRock\data")));
        assert_eq!(places.data(&|_| Some(OsString::from(r"D:\mine"))), Some(PathBuf::from(r"D:\mine")));
    }

    #[test]
    fn the_own_file_round_trips() {
        let game = PathBuf::from(r"D:\Games\Some Game\game_scarlett_master.exe");
        assert_eq!(read_own(&own_text(&game)), Some(game));
        assert_eq!(read_own("; nothing\n"), None);
        assert_eq!(read_own("game =   \n"), None);
    }
}
