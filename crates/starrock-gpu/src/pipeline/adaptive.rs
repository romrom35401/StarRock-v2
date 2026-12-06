//! Optional native PSO retention experiment. Bounds apply to the cache's references,
//! charged by driver blob size. Recording threads and submitted lists hold their own references.
use super::host::HostPipeline;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Instant;

const MIB: u64 = 1 << 20;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Off,
    Fixed,
    Adaptive,
}
fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("STARROCK_PSO_CACHE").as_deref() {
        Ok("adaptive") => Mode::Adaptive,
        Ok("fixed832") => Mode::Fixed,
        _ => Mode::Off,
    })
}
pub(crate) fn enabled() -> bool {
    mode() != Mode::Off
}

struct Policy {
    target_mib: u64,
    candidate: Option<(u64, u64)>,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            target_mib: 832,
            candidate: None,
        }
    }
}
impl Policy {
    fn observe(&mut self, now: u64, available: Option<u64>) {
        let Some(free) = available else {
            self.candidate = None;
            return;
        };
        let gib = 1u64 << 30;
        let next = match self.target_mib {
            _ if free < 2 * gib => 544,
            544 if free >= 3 * gib => 640,
            832 if free < 4 * gib => 640,
            640 if free >= 6 * gib => 832,
            current => current,
        };
        if next == self.target_mib {
            self.candidate = None;
            return;
        }
        let (target, since) = self.candidate.get_or_insert((next, now));
        if *target != next {
            *target = next;
            *since = now;
        }
        let dwell = if next < self.target_mib { 3 } else { 30 };
        if now.saturating_sub(*since) >= dwell {
            self.target_mib = next;
            self.candidate = None;
        }
    }
}

struct Resident {
    pipeline: Arc<HostPipeline>,
    bytes: u64,
    build_us: u64,
}
impl Resident {
    fn score(&self, frame: u64) -> u128 {
        let (cost, active, last) = self
            .pipeline
            .usage
            .as_ref()
            .map(|e| e.retention(self.build_us))
            .unwrap_or((self.build_us, 0, 0));
        let age = 1 + frame.saturating_sub(last) / 120;
        u128::from(cost.max(1)) * u128::from(1 + active.min(240)) * 1_000_000
            / u128::from(self.bytes)
            / u128::from(age)
    }
}
#[derive(Default)]
struct Cache {
    policy: Policy,
    entries: Vec<Resident>,
    bytes: u64,
    evictions: u64,
    rebuilds: u64,
}
fn cache() -> std::sync::MutexGuard<'static, Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}
impl Cache {
    fn trim(&mut self) -> Vec<Resident> {
        let limit = self.policy.target_mib * MIB;
        let mut removed = Vec::new();
        if self.bytes <= limit {
            return removed;
        }
        // Free 3% headroom so a stream of small entries does not sort the cache on each admission.
        let frame = crate::frame::current();
        self.entries
            .sort_by_cached_key(|e| std::cmp::Reverse(e.score(frame)));
        let target = limit - limit / 32;
        while self.bytes > target {
            let item = self
                .entries
                .pop()
                .expect("cache bytes belong to resident entries");
            self.bytes -= item.bytes;
            self.evictions += 1;
            removed.push(item);
        }
        removed
    }
}
pub(crate) fn observe_pressure(now_seconds: u64, available: Option<u64>) {
    if mode() != Mode::Adaptive {
        return;
    }
    // A/B tests can exercise pressure on a high-RAM PC without allocating dummy memory.
    // The test input only lowers what this policy sees. Real heap trimming uses the OS value.
    static BENCH_CEILING: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    let ceiling = BENCH_CEILING.get_or_init(|| {
        std::env::var_os("STARROCK_PSO_BENCH")?;
        std::env::var_os("STARROCK_PSO_BENCH_RAM_FILE").map(Into::into)
    });
    let available = match (available, ceiling) {
        (Some(real), Some(path)) => Some(
            std::fs::read_to_string(path)
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok())
                .map_or(real, |cap| real.min(cap)),
        ),
        (other, _) => other,
    };
    let removed = {
        let mut cache = cache();
        cache.policy.observe(now_seconds, available);
        cache.trim()
    };
    drop(removed);
}
pub(crate) fn stats() -> [u64; 5] {
    if !enabled() {
        return [0; 5];
    }
    let c = cache();
    [
        c.policy.target_mib,
        c.bytes,
        c.entries.len() as u64,
        c.evictions,
        c.rebuilds,
    ]
}
fn admit(pipeline: Arc<HostPipeline>, build_us: u64, rebuilt: bool) {
    let bytes = pipeline.usage.as_ref().map_or(0, |e| e.bytes());
    let bytes = if bytes == 0 { MIB } else { bytes };
    let removed = {
        let mut c = cache();
        c.rebuilds += u64::from(rebuilt);
        if bytes > c.policy.target_mib * MIB {
            return;
        }
        c.bytes += bytes;
        c.entries.push(Resident {
            pipeline,
            bytes,
            build_us,
        });
        c.trim()
    };
    drop(removed);
}

/// The normal cache can lend its permanent object without refcount traffic on each draw.
pub(crate) enum Handle<'a> {
    Borrowed(&'a HostPipeline),
    Shared(Arc<HostPipeline>),
}
impl std::ops::Deref for Handle<'_> {
    type Target = HostPipeline;
    fn deref(&self) -> &HostPipeline {
        match self {
            Self::Borrowed(p) => p,
            Self::Shared(p) => p,
        }
    }
}

pub(super) enum Stored {
    Fixed(Arc<HostPipeline>),
    Managed(Mutex<Weak<HostPipeline>>),
}
impl Stored {
    pub(super) fn new(p: HostPipeline, build_us: u64) -> Self {
        let p = Arc::new(p);
        if !enabled() {
            return Self::Fixed(p);
        }
        let weak = Arc::downgrade(&p);
        admit(p, build_us, false);
        Self::Managed(Mutex::new(weak))
    }
    pub(super) fn acquire(
        &self,
        build: impl FnOnce() -> Option<HostPipeline>,
    ) -> Option<Arc<HostPipeline>> {
        match self {
            Self::Fixed(p) => Some(p.clone()),
            Self::Managed(slot) => {
                let mut weak = slot.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(p) = weak.upgrade() {
                    return Some(p);
                }
                // A single caller reconstructs this description; other native keys remain independent.
                let start = Instant::now();
                let p = Arc::new(build()?);
                *weak = Arc::downgrade(&p);
                admit(p.clone(), start.elapsed().as_micros() as u64, true);
                Some(p)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pressure_requires_separate_entry_exit_and_dwell() {
        let mut p = Policy::default();
        for (now, free, expected) in [
            (0, 3, 832),
            (3, 3, 640),
            (4, 1, 640),
            (7, 1, 544),
            (8, 2, 544),
            (50, 2, 544),
            (51, 3, 544),
            (80, 3, 544),
            (81, 3, 640),
            (82, 6, 640),
            (100, 5, 640),
            (101, 6, 640),
            (130, 6, 640),
            (131, 6, 832),
        ] {
            p.observe(now, Some(free << 30));
            assert_eq!(p.target_mib, expected);
        }
    }
}
