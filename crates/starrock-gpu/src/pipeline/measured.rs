//! Pipelines that delayed a draw or dispatch. Keep these ready across the menu
//! hold on later runs. Keys identify the exact state and quad-mask variant.
//! An optional stage list can seed an existing installation from Tracy's
//! "pipeline: load" zone text, which identifies shaders but omits their state.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::sync::{Mutex, OnceLock};

const KEYS: &str = "slow-pipeline-keys.txt";
const STAGES: &str = "slow-pipeline-stages.txt";
pub(super) const SCAN: &str = "pipeline-scan.tsv";
static SHIPPED: OnceLock<&str> = OnceLock::new();

static TIERS: OnceLock<(&'static [u8], &'static [u8])> = OnceLock::new();

pub(super) fn use_profile(profile: &'static str, loading: &'static [u8], background: &'static [u8]) {
    let _ = TIERS.set((loading, background));
    let _ = SHIPPED.set(profile);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tier { Startup, Loading, Background }

impl Tier {
    fn from_micros(us: u64) -> Self {
        match us {
            50_000.. => Self::Startup,
            16_667.. => Self::Loading,
            _ => Self::Background,
        }
    }
}

#[derive(Default)]
pub(super) struct Profile {
    pub keys: HashSet<String>,
    pub stages: HashSet<String>,
    pub(super) local: HashMap<String, Tier>,
}

impl Profile {
    pub fn tier(&self, key: &str) -> Option<Tier> {
        if let Some(tier) = self.local.get(key) { return Some(*tier); }
        let (loading, background) = TIERS.get()?;
        if key.len() != 32 { return None; }
        let id = u128::from_str_radix(key, 16).ok()?.to_be_bytes();
        let contains = |bytes: &[u8]| bytes.as_chunks::<16>().0.binary_search(&id).is_ok();
        if contains(loading) { Some(Tier::Loading) }
        else if contains(background) { Some(Tier::Background) }
        else { None }
    }
}

fn stage_groups(local: &str, shipped: &str) -> HashSet<String> {
    local.lines().chain(shipped.lines())
        .filter(|s| s.starts_with('[') && s.ends_with(']')).map(str::to_owned).collect()
}

fn exact_keys(local: &str, shipped: &str) -> HashSet<String> {
    local.lines().chain(shipped.lines())
        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_owned).collect()
}

fn scanned(report: &str) -> HashMap<String, Tier> {
    report.split_inclusive('\n').filter_map(|line| {
        let line = line.strip_suffix('\n')?.trim_end_matches('\r');
        let mut fields = line.split('\t');
        let key = fields.next()?;
        if key.len() != 32 || !key.bytes().all(|b| b.is_ascii_hexdigit()) || fields.next()? != "cached" {
            return None;
        }
        let driver_us = fields.next()?;
        // Earlier reports measured only the driver call.
        let ready_us: u64 = fields.next().unwrap_or(driver_us).parse().ok()?;
        Some((key.to_owned(), Tier::from_micros(ready_us)))
    }).collect()
}

#[cfg(test)]
fn scan_keys(report: &str) -> HashSet<String> {
    scanned(report).into_iter().filter(|(_, t)| *t == Tier::Startup).map(|(k, _)| k).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_cost_sets_the_loading_tier_at_one_frame_and_startup_at_fifty_ms() {
        assert!(Tier::from_micros(16_666) == Tier::Background);
        assert!(Tier::from_micros(16_667) == Tier::Loading);
        assert!(Tier::from_micros(49_999) == Tier::Loading);
        assert!(Tier::from_micros(50_000) == Tier::Startup);
    }

    #[test]
    fn scan_counts_full_cached_load_time_and_still_reads_older_reports() {
        let missed = "00000000000000000000000000000001";
        let old_slow = "00000000000000000000000000000002";
        let quick = "00000000000000000000000000000003";
        let cold = "00000000000000000000000000000004";
        let report = format!("{missed}\tcached\t2100\t78000\n{old_slow}\tcached\t50000\n{quick}\tcached\t1000\t2000\n{cold}\tcreated\t60000\t90000\n");
        assert_eq!(scan_keys(&report), HashSet::from([missed.to_owned(), old_slow.to_owned()]));
    }

    #[test]
    fn scan_keeps_slow_cached_loads_separate_from_first_time_compiles() {
        let cold = "00000000000000000000000000000001";
        let fast = "00000000000000000000000000000002";
        let slow = "00000000000000000000000000000003";
        let partial = "00000000000000000000000000000004";
        let log = format!("{cold}\tcreated\t900000\n{fast}\tcached\t49999\n{slow}\tcached\t50000\n{partial}\tcached\t90000");
        assert_eq!(scan_keys(&log), HashSet::from([slow.to_owned()]));
    }

    #[test]
    fn a_new_install_preloads_exact_slow_states_from_the_title_profile() {
        let key = "1234567890abcdef1234567890abcdef";
        assert_eq!(exact_keys("", &format!("# from the scan\n{key}\n")), HashSet::from([key.to_owned()]));
    }

    #[test]
    fn players_get_the_builds_slow_stages_even_without_a_local_recording() {
        let shipped = "# graphics from the title build\n[mesh aa, pixel bb]\n";
        assert!(stage_groups("", shipped).contains("[mesh aa, pixel bb]"));
        let local = "[compute cc]\n[mesh aa, pixel bb]\n";
        assert_eq!(stage_groups(local, shipped), HashSet::from([
            "[compute cc]".to_owned(), "[mesh aa, pixel bb]".to_owned(),
        ]));
    }
}

pub(super) fn previous() -> Option<&'static Profile> {
    static PROFILE: OnceLock<Profile> = OnceLock::new();
    let dir = super::blobs::dir()?;
    Some(PROFILE.get_or_init(|| {
        // The first version recorded only graphics pipelines. Their keys and
        // stage lists still identify the same pipelines.
        let contents = |current: &str, earlier: &str| {
            [current, earlier].map(|name| fs::read_to_string(dir.join(name)).unwrap_or_default()).join("\n")
        };
        let shipped = SHIPPED.get().copied().unwrap_or_default();
        let mut keys = exact_keys(&contents(KEYS, "slow-graphics-keys.txt"), shipped);
        let local = fs::read_to_string(dir.join(SCAN)).map(|report| scanned(&report)).unwrap_or_default();
        keys.extend(local.iter().filter(|(_, t)| **t == Tier::Startup).map(|(k, _)| k.clone()));
        let stages = stage_groups(&contents(STAGES, "slow-graphics-stages.txt"), shipped);
        Profile { keys, stages, local }
    }))
}

static FRESH: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub(super) fn note(key: &str) {
    if previous().is_some_and(|profile| !profile.keys.contains(key)) {
        FRESH.lock().unwrap_or_else(|e| e.into_inner()).push(key.to_owned());
    }
}

pub(super) fn waiting() -> bool {
    !FRESH.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
}

pub(super) fn save() {
    let Some(dir) = super::blobs::dir() else { return };
    let mut keys = std::mem::take(&mut *FRESH.lock().unwrap_or_else(|e| e.into_inner()));
    if keys.is_empty() {
        return;
    }
    keys.sort_unstable();
    keys.dedup();
    // The leading newline ends a partial last key after an interrupted save.
    let batch = format!("\n{}\n", keys.join("\n"));
    let result = fs::OpenOptions::new().create(true).append(true).open(dir.join(KEYS))
        .and_then(|mut file| file.write_all(batch.as_bytes()));
    if let Err(error) = result {
        FRESH.lock().unwrap_or_else(|e| e.into_inner()).extend(keys);
        tracing::warn!(%error, "could not save pipelines that delayed a draw or dispatch");
    }
}
