//! Dev capture of native pipeline reuse. Enable with a pipeline-usage.enabled file beside the engine.
//! Cached blob size is a footprint proxy, not the driver's actual resident allocation.
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(crate) struct Entry {
    active_frames: AtomicU64,
    last_frame_plus_one: AtomicU64,
    blob_bytes: AtomicU64,
    cached_loads: AtomicU64,
    cached_load_us: AtomicU64,
}

impl Entry {
    pub(crate) fn used(&self, frame: u64) {
        let next = frame.saturating_add(1);
        // Only the first successful bind in a frame writes either counter.
        if self.last_frame_plus_one.load(Relaxed) < next
            && self.last_frame_plus_one.fetch_max(next, Relaxed) < next
        {
            self.active_frames.fetch_add(1, Relaxed);
        }
    }

    pub(super) fn bytes(&self) -> u64 { self.blob_bytes.load(Relaxed) }
    pub(super) fn retention(&self, fallback_us: u64) -> (u64, u64, u64) {
        let cost = self.cached_load_us.load(Relaxed).checked_div(self.cached_loads.load(Relaxed)).unwrap_or(fallback_us);
        (cost, self.active_frames.load(Relaxed), self.last_frame_plus_one.load(Relaxed).saturating_sub(1))
    }

    fn sample(&self) -> Sample {
        Sample {
            active_frames: self.active_frames.load(Relaxed),
            last_frame_plus_one: self.last_frame_plus_one.load(Relaxed),
            blob_bytes: self.blob_bytes.load(Relaxed),
            cached_loads: self.cached_loads.load(Relaxed),
            cached_load_us: self.cached_load_us.load(Relaxed),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Sample {
    active_frames: u64,
    last_frame_plus_one: u64,
    blob_bytes: u64,
    cached_loads: u64,
    cached_load_us: u64,
}

struct Profile {
    file: PathBuf,
    entries: Mutex<HashMap<Arc<str>, Arc<Entry>>>,
    previous: Mutex<HashMap<Arc<str>, Sample>>,
}

static PROFILE: OnceLock<Option<Profile>> = OnceLock::new();

pub(super) fn entry(name: &str) -> Option<Arc<Entry>> {
    if !enabled() { return None; }
    let dir = super::blobs::dir()?;
    let profile = PROFILE
        .get_or_init(|| {
            let epoch = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_millis();
            let file = dir.join(format!("pipeline-usage-{epoch}-{}.tsv", std::process::id()));
            tracing::info!(path = %file.display(), "pipeline usage capture enabled");
            Some(Profile {
                file,
                entries: Mutex::default(),
                previous: Mutex::default(),
            })
        })
        .as_ref()?;
    let mut entries = profile.entries.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = entries.get(name) {
        return Some(entry.clone());
    }
    let entry = Arc::new(Entry::default());
    entries.insert(Arc::from(name), entry.clone());
    Some(entry)
}

pub(super) fn observed(name: &str, bytes: usize, cached_load: Option<Duration>) {
    if let Some(entry) = entry(name) {
        entry.blob_bytes.store(bytes as u64, Relaxed);
        if let Some(elapsed) = cached_load {
            entry
                .cached_load_us
                .fetch_add(elapsed.as_micros() as u64, Relaxed);
            entry.cached_loads.fetch_add(1, Relaxed);
        }
    }
}

pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| super::adaptive::enabled() || std::env::current_exe().is_ok_and(|exe| exe.with_file_name("pipeline-usage.enabled").is_file()))
}

pub(super) fn save() {
    if let Some(Some(profile)) = PROFILE.get() {
        let frame = crate::frame::current();
        if let Err(error) = super::residency::save(&profile.file.with_extension("memory.tsv"), frame) {
            tracing::warn!(%error, "pipeline memory capture could not be written");
        }
        if let Err(error) = profile.write(frame) {
            tracing::warn!(%error, "pipeline usage capture could not be written");
        }
    }
}

impl Profile {
    fn write(&self, frame: u64) -> io::Result<()> {
        // Only the background writer and shutdown take this lock. Draws use atomics.
        let mut previous = self.previous.lock().unwrap_or_else(|e| e.into_inner());
        let changed: Vec<_> = self
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter_map(|(key, entry)| {
                let sample = entry.sample();
                (previous.get(key) != Some(&sample)).then(|| (key.clone(), sample))
            })
            .collect();
        if changed.is_empty() {
            return Ok(());
        }

        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file)?;
        let header = file.metadata()?.len() == 0;
        let mut out = BufWriter::new(file);
        if header {
            writeln!(
                out,
                "sample_frame\tnative_key\tcached_blob_bytes\tcached_loads\tcached_load_us_total\tactive_frames\tlast_used_frame"
            )?;
        }
        for (key, sample) in &changed {
            let last = sample
                .last_frame_plus_one
                .checked_sub(1)
                .map(|v| v.to_string())
                .unwrap_or_default();
            writeln!(
                out,
                "{frame}\t{key}\t{}\t{}\t{}\t{}\t{last}",
                sample.blob_bytes, sample.cached_loads, sample.cached_load_us, sample.active_frames
            )?;
        }
        out.flush()?;
        previous.extend(changed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_retains_frequency_windows_and_size_without_inventing_a_reload_cost() {
        let file = std::env::temp_dir().join(format!(
            "starrock-usage-test-{}-{}.tsv",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let entry = Arc::new(Entry::default());
        entry.blob_bytes.store(4096, Relaxed);
        let profile = Profile {
            file: file.clone(),
            entries: Mutex::new(HashMap::from([(Arc::from("shadow"), entry.clone())])),
            previous: Mutex::default(),
        };
        profile.write(1).unwrap();
        entry.used(5);
        entry.used(5);
        entry.used(7);
        entry.cached_loads.store(1, Relaxed);
        entry.cached_load_us.store(55_000, Relaxed);
        profile.write(10).unwrap();
        profile.write(11).unwrap();
        let data = std::fs::read_to_string(&file).unwrap();
        std::fs::remove_file(file).unwrap();
        assert_eq!(
            data.lines().skip(1).collect::<Vec<_>>(),
            [
                "1\tshadow\t4096\t0\t0\t0\t",
                "10\tshadow\t4096\t1\t55000\t2\t7"
            ]
        );
    }

    #[test]
    fn frequency_counts_distinct_active_frames_not_repeated_draws() {
        let entry = Entry::default();
        for frame in [0, 0, 1, 1, 12, 12, 11] {
            entry.used(frame);
        }
        assert_eq!(entry.active_frames.load(Relaxed), 3);
        assert_eq!(entry.last_frame_plus_one.load(Relaxed), 13);
    }
}
