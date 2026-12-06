//! Starting the game: `starrock-engine.exe run "<game>" --execute` from the
//! launcher's folder, in the game's folder, with no console window, its
//! output into `last-run.log`, and the variables the engine reads set where
//! the user has not set them; and, when it has stopped, the log's line
//! that says why.

use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use crate::places::Places;

/// How the game is started.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// The game's folder.
    pub folder: PathBuf,
    /// The variables set for it: those the user has not set.
    pub env: Vec<(&'static str, PathBuf)>,
    pub log: PathBuf,
}

/// The plan to start the game at `game`; `user_env` is the user's
/// environment, which the game gets as it is, with what it lacks added.
pub fn plan(places: &Places, game: &Path, user_env: &dyn Fn(&str) -> Option<OsString>) -> Result<Plan, String> {
    let user = places.user.as_ref().ok_or("LOCALAPPDATA is not set: there is no place for the caches and saves")?;
    let missing = |key: &str| user_env(key).is_none_or(|v| v.is_empty());
    let shaders = crate::shaders::resolve(places, Some(game), user_env);
    // Reuse a player's existing DLSS runtime when the installed package has none.
    let engine = places.engine();
    let dlss = engine.parent().into_iter()
        .chain(shaders.as_deref().and_then(Path::parent))
        .flat_map(|base| ["", "bin", "streamline", "bin/streamline", "release"].into_iter().map(move |sub| {
            if sub.is_empty() { base.to_owned() } else { base.join(sub) }
        }))
        .find(|dir| dir.join("nvngx_dlss.dll").is_file());
    let wanted = [
        ("STARROCK_CACHE_DIR", Some(user.join("cache"))),
        ("STARROCK_DATA_DIR", Some(user.join("data"))),
        ("STARROCK_DLSS_PATH", dlss),
        ("STARROCK_MNK_BINDINGS", places.bindings()),
    ];
    let mut env: Vec<_> = wanted.into_iter().filter_map(|(key, value)| Some((key, value?))).filter(|(key, _)| missing(key)).collect();
    if let Some(dir) = shaders {
        if user_env("STARROCK_SHADER_REPLACE").as_deref() != Some(dir.as_os_str()) {
            env.push(("STARROCK_SHADER_REPLACE", dir));
        }
    }
    Ok(Plan {
        program: engine,
        args: vec!["run".into(), game.as_os_str().to_owned(), "--execute".into()],
        folder: game.parent().unwrap_or(Path::new(".")).to_owned(),
        env,
        log: user.join("last-run.log"),
    })
}

pub fn scan_plan(places: &Places, game: &Path, env: &dyn Fn(&str) -> Option<OsString>) -> Result<Plan, String> {
    let mut scan = plan(places, game, env)?;
    scan.args = vec!["scan-pipelines".into()];
    scan.log = places.scan_log().ok_or("Windows user folder unavailable")?;
    Ok(scan)
}

/// Starts what `plan` says: no console window, nothing to read, its output
/// and errors into the log, made anew.
pub fn start(plan: &Plan) -> std::io::Result<Child> {
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    if let Some(dir) = plan.log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let log = std::fs::File::create(&plan.log)?;
    Command::new(&plan.program)
        .args(&plan.args)
        .current_dir(&plan.folder)
        .envs(plan.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
}

/// The end of the log at `path`, its last 64 KiB at most.
pub fn tail(path: &Path) -> String {
    let Ok(mut f) = std::fs::File::open(path) else { return String::new() };
    let len = f.metadata().map_or(0, |m| m.len());
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(64 << 10)));
    let mut bytes = Vec::new();
    let _ = f.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The line of a log that says best why the game stopped: the last that
/// starts with `Error` (how `starrock-engine` says what it stopped for), else the
/// last that says something panicked, else the last with words in it.
/// Colour codes are taken out, and a long line is cut.
pub fn last_words(log: &str) -> Option<String> {
    let lines: Vec<String> = log.lines().rev().take(400).map(plain).filter(|l| l.chars().any(char::is_alphanumeric)).collect();
    let line = lines
        .iter()
        .find(|l| l.starts_with("Error"))
        .or_else(|| lines.iter().find(|l| l.contains("panicked")))
        .or_else(|| lines.first())?;
    let mut line = line.clone();
    if line.chars().count() > 240 {
        line = line.chars().take(239).collect::<String>() + "\u{2026}";
    }
    Some(line)
}

/// `line` without terminal colour codes, trimmed.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // ESC [ ... a letter.
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        out.push(c);
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(dir: &Path) -> Places {
        Places { home: dir.join("home"), user: Some(dir.join("user").join("StarRock")) }
    }

    #[test]
    fn the_plan_adds_only_what_the_user_has_not_set() {
        let dir = std::env::temp_dir().join(format!("starrock-test-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = places(&dir);
        crate::preview::stand_in_shaders(&p.home.join("shader-replace")).unwrap();
        std::fs::write(p.home.join("bindings.ini"), b"").unwrap();
        let game = PathBuf::from(r"D:\Games\The Game\game_scarlett_master.exe");
        let user = p.user.clone().unwrap();

        let plan = plan(&p, &game, &|_| None).unwrap();
        assert_eq!(plan.program, p.home.join("starrock-engine.exe"));
        assert_eq!(plan.args, [OsString::from("run"), game.clone().into(), "--execute".into()]);
        assert_eq!(plan.folder, PathBuf::from(r"D:\Games\The Game"));
        assert_eq!(plan.log, user.join("last-run.log"));
        assert_eq!(
            plan.env,
            [
                ("STARROCK_CACHE_DIR", user.join("cache")),
                ("STARROCK_DATA_DIR", user.join("data")),
                ("STARROCK_MNK_BINDINGS", p.home.join("bindings.ini")),
                ("STARROCK_SHADER_REPLACE", p.home.join("shader-replace")),
            ]
        );

        // The user's own are kept: not set again; an empty one counts as unset.
        let mine = |k: &str| match k {
            "STARROCK_DATA_DIR" => Some(OsString::from(r"E:\saves")),
            "STARROCK_SHADER_REPLACE" => Some(OsString::from(r"E:\shaders")),
            "STARROCK_CACHE_DIR" => Some(OsString::new()),
            _ => None,
        };
        let keys: Vec<&str> = super::plan(&p, &game, &mine).unwrap().env.iter().map(|(k, _)| *k).collect();
        assert_eq!(keys, ["STARROCK_CACHE_DIR", "STARROCK_MNK_BINDINGS"]);

        // Nothing found beside: not set, and the engine says what it misses.
        let bare = Places { home: dir.join("nowhere"), ..p.clone() };
        let keys: Vec<&str> = super::plan(&bare, &game, &|_| None).unwrap().env.iter().map(|(k, _)| *k).collect();
        assert_eq!(keys, ["STARROCK_CACHE_DIR", "STARROCK_DATA_DIR"]);
        assert!(super::plan(&Places { user: None, ..p }, &game, &|_| None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stand-in for the engine (the system's `cmd.exe`) started as a plan
    /// starts the game: in its folder, with the variables, its output in
    /// the log, and its exit code seen.
    #[test]
    fn a_stand_in_starts_with_the_plans_folder_variables_and_log() {
        let dir = std::env::temp_dir().join(format!("starrock-test-start-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("game folder");
        std::fs::create_dir_all(&folder).unwrap();
        let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let plan = Plan {
            program: system.join("System32").join("cmd.exe"),
            args: vec!["/d".into(), "/c".into(), "cd & echo %STARROCK_TEST_VAR% & echo Error: stand-in stopped 1>&2 & exit 3".into()],
            folder: folder.clone(),
            env: vec![("STARROCK_TEST_VAR", PathBuf::from(r"C:\some where"))],
            log: dir.join("logs").join("last-run.log"),
        };
        let mut child = start(&plan).unwrap();
        let code = child.wait().unwrap().code();
        assert_eq!(code, Some(3));
        let log = tail(&plan.log);
        assert!(log.contains(&*folder.to_string_lossy()), "{log}");
        assert!(log.contains(r"C:\some where"), "{log}");
        assert_eq!(last_words(&log).as_deref(), Some("Error: stand-in stopped"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_last_words_are_the_error_else_a_panic_else_the_last_line() {
        let log = "starting\nError: no replacement shaders: none of these folders exists\n\n  \n";
        assert_eq!(last_words(log).as_deref(), Some("Error: no replacement shaders: none of these folders exists"));
        let log = "a\nthread 'main' panicked at src\\x.rs:1:2:\nboom\nnote: run with `RUST_BACKTRACE=1`\n";
        assert_eq!(last_words(log).as_deref(), Some("thread 'main' panicked at src\\x.rs:1:2:"));
        let log = "\u{1b}[33mWARN\u{1b}[0m something odd\n----\n";
        assert_eq!(last_words(log).as_deref(), Some("WARN something odd"));
        assert_eq!(last_words("\n \n---\n"), None);
        let long = "x".repeat(500);
        assert_eq!(last_words(&long).unwrap().chars().count(), 240);
    }
}
