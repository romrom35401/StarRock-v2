//! Compute pipelines actually requested by the time the opening world scene has run.
//! Each distinct opening adds a complete snapshot. Concurrent runs can learn
//! different routes without replacing each other's observations.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::OnceLock;

const DIRECTORY: &str = "opening-compute-v1";

static SHIPPED: OnceLock<&'static str> = OnceLock::new();

/// Register this title build's first-mission list before pipeline creation.
pub(super) fn use_early_pipelines(keys: &'static str) {
    let _ = SHIPPED.set(keys);
}

fn include_shipped(observed: &mut HashSet<String>, shipped: &str) {
    // With no complete opening, the normal policy prepares every compute pipeline.
    if !observed.is_empty() {
        observed.extend(shipped.lines()
            .filter(|key| key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_owned));
    }
}

fn read(dir: &Path) -> HashSet<String> {
    let mut keys = HashSet::new();
    let Ok(files) = fs::read_dir(dir) else { return keys };
    for file in files.flatten() {
        let path = file.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("keys") {
            continue;
        }
        let Ok(body) = fs::read_to_string(&path) else { continue };
        let digest = blake3::hash(body.as_bytes()).to_hex();
        if path.file_stem().and_then(|stem| stem.to_str()) == Some(digest.as_str())
            && body.lines().all(|key| key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            keys.extend(body.lines().map(str::to_owned));
        }
    }
    keys
}

pub(super) fn previous() -> Option<&'static HashSet<String>> {
    static KEYS: OnceLock<HashSet<String>> = OnceLock::new();
    let dir = super::blobs::dir()?;
    let keys = KEYS.get_or_init(|| {
        let mut keys = read(&dir.join(DIRECTORY));
        let observed_compute = keys.len();
        include_shipped(&mut keys, SHIPPED.get().copied().unwrap_or_default());
        tracing::info!(observed_compute, additional_build_keys = keys.len() - observed_compute,
            "startup: compute warmup includes previous openings and the title build's first mission");
        keys
    });
    (!keys.is_empty()).then_some(keys)
}

fn write(dir: &Path, mut keys: Vec<String>) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    keys.sort_unstable();
    let body = keys.join("\n");
    let digest = blake3::hash(body.as_bytes()).to_hex();
    let tmp = dir.join(format!("{digest}.{}.tmp", std::process::id()));
    fs::write(&tmp, body)?;
    fs::rename(tmp, dir.join(format!("{digest}.keys")))
}

pub(super) fn record(keys: Vec<String>) {
    let Some(dir) = super::blobs::dir() else { return };
    if keys.is_empty() || previous().is_some_and(|known| keys.iter().all(|key| known.contains(key))) {
        return;
    }
    let compute = keys.len();
    match write(&dir.join(DIRECTORY), keys) {
        Ok(()) => tracing::info!(compute, "startup: saved compute pipelines used in the opening scene"),
        Err(error) => tracing::warn!(%error, "startup: could not save the opening scene's compute pipelines"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_openings_also_prepare_the_titles_known_first_mission_compute() {
        let local = "a".repeat(32);
        let mission = "b".repeat(32);
        let shipped = format!("# first mission\n{mission}\n");
        let mut keys = HashSet::new();
        include_shipped(&mut keys, &shipped);
        assert!(keys.is_empty(), "a first run still prepares all compute");
        keys.insert(local.clone());
        include_shipped(&mut keys, &shipped);
        assert_eq!(keys, HashSet::from([local, mission]));
    }

    #[test]
    fn reads_complete_openings_and_ignores_an_interrupted_recording() {
        let dir = std::env::temp_dir().join(format!("starrock-opening-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let a = "a".repeat(32);
        let b = "b".repeat(32);
        fs::write(dir.join("unfinished.tmp"), &a).unwrap();
        fs::write(dir.join("damaged.keys"), &b).unwrap();
        assert!(read(&dir).is_empty());
        write(&dir, vec![a.clone()]).unwrap();
        write(&dir, vec![b.clone()]).unwrap();
        assert_eq!(read(&dir), HashSet::from([a, b]));
        fs::remove_dir_all(dir).unwrap();
    }
}
