//! What the game needs before it can start, checked in a moment from what
//! is on the disk: the engine and its graphics files beside the launcher,
//! the shaders, the mouse and keyboard's bindings, and a place for the
//! saves. The game itself is HOME's first step, not one of these.
//!
//! Each says in plain words what is wrong and what to do about it.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::places::Places;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Good,
    /// Wrong, but the game starts without it.
    Warn,
    /// The game cannot start.
    Bad,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub mark: Mark,
    /// Its name, shown small when all is well.
    pub name: &'static str,
    /// What is wrong, short; and what to do about it.
    pub problem: String,
    pub fix: String,
}

impl Check {
    fn good(name: &'static str) -> Check {
        Check { mark: Mark::Good, name, problem: String::new(), fix: String::new() }
    }

    fn bad(mark: Mark, name: &'static str, problem: &str, fix: String) -> Check {
        Check { mark, name, problem: problem.to_owned(), fix }
    }
}

/// The checks, in the order shown.
pub fn run(places: &Places, game: Option<&std::path::Path>, user_env: &dyn Fn(&str) -> Option<OsString>) -> Vec<Check> {
    checks(places, game, user_env, starrock_gpu::memory_saver::warn_low_ram())
}

fn checks(places: &Places, game: Option<&std::path::Path>, user_env: &dyn Fn(&str) -> Option<OsString>, below_32_gb: bool) -> Vec<Check> {
    let set = |key: &str| user_env(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut out = Vec::new();
    out.push(if places.engine().is_file() {
        Check::good("STARROCK FILES")
    } else {
        let fix = "EXTRACT THE WHOLE STARROCK ZIP AGAIN TO RESTORE THE ENGINE.";
        Check::bad(Mark::Bad, "STARROCK FILES", "STARROCK FILES MISSING", fix.to_owned())
    });
    out.push(if places.graphics().is_file() {
        Check::good("GRAPHICS FILES")
    } else {
        let fix = "EXTRACT THE WHOLE STARROCK ZIP AGAIN TO RESTORE THE D3D12 FOLDER.";
        Check::bad(Mark::Bad, "GRAPHICS FILES", "GRAPHICS FILES MISSING", fix.to_owned())
    });
    out.push(if crate::shaders::resolve(places, game, user_env).is_some() {
        Check::good("SHADERS")
    } else {
        Check::bad(Mark::Bad, "SHADERS", "SHADER FOLDER NEEDED",
            "CHOOSE YOUR EXISTING SHADER-REPLACE FOLDER OR THE INSTALLATION THAT CONTAINS IT.".to_owned())
    });
    let bindings = match set("STARROCK_MNK_BINDINGS") {
        Some(file) => file.is_file(),
        None => places.bindings().is_some(),
    };
    out.push(if bindings {
        Check::good("MOUSE AND KEYBOARD")
    } else {
        let fix = "bindings.ini IS NOT NEXT TO StarRock.exe, SO ONLY A CONTROLLER WORKS IN THE GAME.";
        Check::bad(Mark::Warn, "MOUSE AND KEYBOARD", "MOUSE AND KEYBOARD OFF", fix.to_owned())
    });
    if below_32_gb {
        out.push(Check::bad(Mark::Warn, "SYSTEM RAM", "LESS THAN 32 GB OF SYSTEM RAM",
            "THE GAME IS UNLIKELY TO RUN RELIABLY, EVEN WITH MEMORY SAVER. WE RECOMMEND 48 GB OR MORE.".to_owned()));
    }
    if places.user.is_none() {
        let fix = "WINDOWS DOES NOT SAY WHERE YOUR APP FILES GO (LOCALAPPDATA). SIGN IN AGAIN OR RESTART THE PC.";
        out.push(Check::bad(Mark::Bad, "SAVES", "NO PLACE FOR SAVES", fix.to_owned()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_missing_piece_is_said_and_found_ones_are_good() {
        let dir = std::env::temp_dir().join(format!("starrock-test-checks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.join("StarRock");
        std::fs::create_dir_all(&home).unwrap();
        let places = Places { home: home.clone(), user: Some(dir.join("user")) };
        let marks = |env: &dyn Fn(&str) -> Option<OsString>| -> Vec<Mark> { checks(&places, None, env, false).iter().map(|c| c.mark).collect() };
        assert_eq!(marks(&|_| None), [Mark::Bad, Mark::Bad, Mark::Bad, Mark::Warn]);
        std::fs::write(home.join("starrock-engine.exe"), b"MZ").unwrap();
        std::fs::create_dir_all(home.join("D3D12")).unwrap();
        std::fs::write(home.join("D3D12").join("D3D12Core.dll"), b"MZ").unwrap();
        std::fs::create_dir_all(home.join("shader-replace")).unwrap();
        // An empty shader folder is not enough.
        let checks = run(&places, None, &|_| None);
        assert_eq!(checks[2].mark, Mark::Bad);
        assert!(checks[2].fix.contains("CHOOSE"));
        crate::preview::stand_in_shaders(&home.join("shader-replace")).unwrap();
        std::fs::write(home.join("bindings.ini"), b"").unwrap();
        assert_eq!(marks(&|_| None), [Mark::Good; 4]);
        let limited = super::checks(&places, None, &|_| None, true);
        let warning = limited.iter().find(|c| c.name == "SYSTEM RAM").unwrap();
        assert_eq!(warning.mark, Mark::Warn);
        assert!(warning.problem.contains("LESS THAN 32 GB") && warning.fix.contains("48 GB"));
        assert!(limited.iter().all(|c| c.mark != Mark::Bad));
        // A folder the user named is the one checked.
        let named = |k: &str| (k == "STARROCK_SHADER_REPLACE").then(|| OsString::from(r"Z:\no such folder"));
        let checks = run(&places, None, &named);
        assert_eq!(checks[2].mark, Mark::Bad);
        assert!(checks[2].fix.contains("CHOOSE"));
        // No LOCALAPPDATA: no place for the saves.
        let homeless = Places { user: None, ..places.clone() };
        assert_eq!(run(&homeless, None, &|_| None).last().unwrap().mark, Mark::Bad);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
