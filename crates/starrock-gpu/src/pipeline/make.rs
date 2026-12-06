//! Workers prepare the pipelines listed by an earlier run ([`listed`]) and
//! those the title creates. Once an opening has been observed, compute
//! pipelines are prepared ahead of use if seen in an opening or measured
//! as slow during play. The title is kept at
//! its menu until the queue is empty ([`holding_input`]), with the count
//! across the top of the picture ([`progress`]). Translating a shader and
//! the host driver's compile take from milliseconds to seconds each, and
//! the title draws with any of its 84,000 pipelines with no word before:
//! made at the first draw, each held the title's thread for its making
//! (one run: 1,050 first uses in 19 minutes of driving, 809 made by
//! title threads).
//!
//! A draw or dispatch whose pipeline is still not made (a first run has no
//! list, and the title creates its second batch 23 s before its world)
//! asks for it ahead of the queue and waits ([`ready`]).
//!
//! A graphics pipeline made before any draw asked for it, unless a previous
//! run measured it as slow to load, is released as
//! soon as it is made ([`Pending::make`]): what its making leaves is its
//! cached blob on disk (`super::blobs`), compiled if the host had none or
//! refused the one it had, and the first draw with it makes it again from
//! that blob, in milliseconds, on the thread that asks ([`claim`]). Kept
//! alive, each of the 95,000 held its own cache of the driver's code and
//! its SPIR-V in the host's memory for the whole run (11.7 GB resident in
//! one run, the size of the blobs on disk), for the few thousand a
//! session draws with.
//!
//! A compute pipeline is kept from its making on, as the title holds its
//! own: it creates each of its few thousand before its world. They are the
//! slowest to make again from a blob, a thread that dispatches with one not
//! made makes it itself, and a dispatch dropped meanwhile loses what later
//! passes and frames read ([`Pending::lasting`]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::adaptive::{Handle, Stored};
use super::Shader;
use super::measured::Tier;
use super::host::{GraphicsState, HostPipeline};

/// What a host pipeline is made from, and the host pipeline once made.
pub(crate) struct Pending {
    shaders: Vec<Arc<Shader>>,
    pub(crate) graphics: Option<Box<GraphicsState>>,
    queue_state: AtomicU8,
    made: OnceLock<Option<Stored>>,
    /// What identifies it across runs (shader containers and state).
    key: String,
    /// The frame a draw or dispatch first asked for it in ([`first_ask`]).
    asked: AtomicU64,
    /// It was made with nothing asking for it and released
    /// ([`Pending::make`]): the title's creation of it queues it no more
    /// ([`queue`]), the first draw or dispatch with it does.
    warmed: AtomicBool,
    /// Draws and dispatches dropped while it was being made: how many, the
    /// first and the last frame ([`note_dropped`]).
    #[cfg(feature = "diagnostics")]
    dropped: Mutex<Option<(u64, u64, u64)>>,
    /// The quad mask variant of this one's pipeline ([`Pending::quad_of`]),
    /// made with its graphics state.
    base: Option<Arc<Pending>>,
    /// Fast path for pipelines unaffected by a live shader reload.
    has_live: AtomicBool,
    live_reload: Mutex<(u64, Option<Arc<Stored>>)>,
    /// Not a title pipeline's: a job that makes another's host pipeline
    /// again for a live reload ([`remake_with`]).
    remake: Option<Box<Remake>>,
}

// SAFETY: D3D12 objects are free-threaded; the graphics state (whose input
// elements point into its own names) is only read after creation.
unsafe impl Send for Pending {}
// SAFETY: as above.
unsafe impl Sync for Pending {}

impl Pending {
    pub(crate) fn new(shaders: Vec<Arc<Shader>>, graphics: Option<Box<GraphicsState>>) -> Pending {
        let key = key_of(shaders.iter().map(|s| (s.stage, s.hash.as_str())), graphics.as_deref());
        Pending {
            shaders,
            graphics,
            queue_state: AtomicU8::new(NOT_QUEUED),
            made: OnceLock::new(),
            key,
            asked: AtomicU64::new(u64::MAX),
            warmed: AtomicBool::new(false),
            #[cfg(feature = "diagnostics")]
            dropped: Mutex::new(None),
            base: None,
            has_live: AtomicBool::new(false),
            live_reload: Mutex::new((0, None)),
            remake: None,
        }
    }

    /// What the quad mask variant of `base`'s host pipeline is made from
    /// (`super::quad_pipeline`): the same shaders and graphics state, and a key
    /// of its own.
    pub(crate) fn quad_of(base: &Arc<Pending>) -> Pending {
        Pending {
            shaders: base.shaders.clone(),
            graphics: None,
            queue_state: AtomicU8::new(NOT_QUEUED),
            made: OnceLock::new(),
            key: quad_key(&base.key),
            asked: AtomicU64::new(u64::MAX),
            warmed: AtomicBool::new(false),
            #[cfg(feature = "diagnostics")]
            dropped: Mutex::new(None),
            base: Some(base.clone()),
            has_live: AtomicBool::new(false),
            live_reload: Mutex::new((0, None)),
            remake: None,
        }
    }

    /// The job that makes `target`'s host pipeline again for live reload
    /// `reload` ([`remake_with`]).
    fn remake_of(target: &Arc<Pending>, reload: u64, remakes: &Arc<Remakes>) -> Pending {
        Pending {
            shaders: target.shaders.clone(),
            graphics: None,
            queue_state: AtomicU8::new(NOT_QUEUED),
            made: OnceLock::new(),
            key: target.key.clone(),
            asked: AtomicU64::new(u64::MAX),
            warmed: AtomicBool::new(false),
            #[cfg(feature = "diagnostics")]
            dropped: Mutex::new(None),
            base: None,
            has_live: AtomicBool::new(false),
            live_reload: Mutex::new((0, None)),
            remake: Some(Box::new(Remake { target: target.clone(), reload, remakes: remakes.clone() })),
        }
    }

    /// Its host pipeline, made from its shaders' code in use
    /// (`super::Shader::code`) and its graphics state, or its base's for a
    /// quad mask variant.
    fn build(&self) -> Option<HostPipeline> {
        match &self.base {
            None => HostPipeline::new(&self.shaders, self.graphics.as_deref(), false),
            Some(base) => {
                let made = HostPipeline::new(&self.shaders, base.graphics.as_deref(), true);
                if let Some(p) = &made {
                    tracing::debug!(shaders = ?self.shaders, pixel_stage_added = p.quad_stage, "quad mask variant: made");
                    #[cfg(feature = "diagnostics")]
                    crate::draw::quad_variant_made(p.quad_stage);
                }
                made
            }
        }
    }

    fn live(&self) -> Option<Arc<Stored>> {
        if !self.has_live.load(Ordering::Acquire) { return None; }
        self.live_reload.lock().unwrap_or_else(|e| e.into_inner()).1.clone()
    }

    fn put_live(&self, made: HostPipeline, reload: u64, build_us: u64) -> bool {
        let mut state = self.live_reload.lock().unwrap_or_else(|e| e.into_inner());
        if !newer(state.0, reload) {
            drop(state);
            crate::host::retire(made);
            return false;
        }
        state.0 = reload;
        let old = state.1.replace(Arc::new(Stored::new(made, build_us)));
        self.has_live.store(true, Ordering::Release);
        drop(state);
        if let Some(old) = old { bury(old); }
        true
    }

    /// Whether a live reload's remake of its host pipeline is due
    /// ([`remake_with`]): it has one made or being made (a worker or a
    /// title thread may have read the code before it changed), or one a reload
    /// made. One not made (queued, or made only for its blob and let go) is
    /// made later from the code in use then.
    fn remade_on_reload(&self) -> bool {
        self.remake.is_none()
            && (self.made.get().is_some()
                || self.queue_state.load(Ordering::Relaxed) == MAKING
                || self.has_live.load(Ordering::Acquire))
    }

    /// What identifies it across runs ([`key_of`]).
    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    /// Makes the host pipeline, and keeps it for compute, a measured slow
    /// graphics pipeline, a draw that asked for it, or a failure (kept
    /// as the answer). An unmeasured graphics pipeline nothing asked for is
    /// released, its blob on disk, and stands as not queued again. That
    /// choice is made under the queue's lock, where a first ask queues it
    /// ([`start`]): an ask before the choice is seen by it, and one after
    /// finds the pipeline not queued.
    fn make(&self) {
        let began = Instant::now();
        if let Some(remake) = &self.remake {
            let made = remake.target.build();
            let kept = made.is_some_and(|made| remake.target.put_live(made, remake.reload, began.elapsed().as_micros() as u64));
            remake.remakes.done(kept);
            let _ = self.made.set(None);
            return;
        }
        if self.made.get().is_some() {
            return;
        }
        let host = || self.build();
        // An unmeasured graphics pipeline nothing has asked for is made only for its
        // blob (released below), so not at all when its blob is there
        // already (`super::blobs::unless_on_disk`): at a start after the
        // first, the listed ones were all read and created from their blobs
        // and released again, 102,687 in 43 to 47 s of the menu's hold
        // (two runs: 17 GB of blobs read). A draw asking for it
        // since makes it now; one asking later finds it released.
        let unasked_graphics = !self.computes() && self.asked.load(Ordering::Relaxed) == u64::MAX;
        let ahead_of_draw = unasked_graphics && super::measured::previous()
            .is_some_and(|profile| self.matches_measurement(&profile.keys, &profile.stages)
                || profile.tier(&self.key) == Some(Tier::Loading));
        let warming = unasked_graphics && !ahead_of_draw;
        let (mut made, passed) = super::blobs::unless_on_disk(warming, host);
        if passed {
            let released = {
                let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
                let asked = self.asked.load(Ordering::Relaxed) != u64::MAX;
                if !asked {
                    self.warmed.store(true, Ordering::Relaxed);
                    self.queue_state.store(NOT_QUEUED, Ordering::Relaxed);
                }
                !asked
            };
            if released {
                let (lock, done) = &DONE;
                let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
                done.notify_all();
                return;
            }
            made = host();
        }
        let compute = made.is_some() && self.computes();
        let keep = made.is_none() || compute || ahead_of_draw || {
            let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
            let asked = self.asked.load(Ordering::Relaxed) != u64::MAX;
            if !asked {
                self.warmed.store(true, Ordering::Relaxed);
                self.queue_state.store(NOT_QUEUED, Ordering::Relaxed);
            }
            asked
        };
        if keep {
            if ahead_of_draw && made.is_some() {
                MEASURED_READY.fetch_add(1, Ordering::Relaxed);
            }
            let kept = if compute { &KEPT_COMPUTE } else { &KEPT_FOR_DRAWS };
            kept.fetch_add(u64::from(made.is_some()), Ordering::Relaxed);
            let _ = self.made.set(made.map(|p| Stored::new(p, began.elapsed().as_micros() as u64)));
        } else {
            RELEASED.fetch_add(1, Ordering::Relaxed);
            drop(made);
        }
        {
            let (lock, done) = &DONE;
            let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
            done.notify_all();
        }
        #[cfg(feature = "diagnostics")]
        if let Some((count, first, last)) = self.dropped.lock().unwrap_or_else(|e| e.into_inner()).take() {
            tracing::debug!(
                count,
                first,
                last,
                shaders = %self.named(),
                "pipeline: made after draws or dispatches with it were dropped while it was being made"
            );
        }
    }

    /// Whether it is a compute pipeline.
    fn computes(&self) -> bool {
        matches!(self.shaders.as_slice(), [only] if only.stage == "compute")
    }

    fn prepare_at_creation(&self, opening: Option<&HashSet<String>>, measured: Option<&super::measured::Profile>) -> bool {
        !self.computes() || opening.is_none_or(|keys| keys.contains(&self.key))
            || measured.is_some_and(|profile| self.matches_measurement(&profile.keys, &profile.stages))
    }

    fn matches_measurement(&self, keys: &HashSet<String>, stages: &HashSet<String>) -> bool {
        keys.contains(&self.key) || (!stages.is_empty() && stages.contains(&format!("{:?}", self.shaders)))
    }

    /// Whether what a draw or dispatch with it would have written can be
    /// lost for good when it is dropped ([`wait_lasting`]): a dispatch's
    /// results are read by later passes and frames, and the title's
    /// decoration bake draws its characters' skin once, while it loads.
    fn lasting(&self) -> bool {
        self.computes()
            || self.shaders.iter().any(|s| crate::draw::BAKE_PIXEL_SHADERS.contains(&s.hash.as_str()))
    }

    /// Its shaders with the title's names for them, from their containers
    /// (diagnostics).
    #[cfg(feature = "diagnostics")]
    fn named(&self) -> String {
        let named: Vec<String> = self
            .shaders
            .iter()
            .map(|s| format!("{} {} {}", s.stage, s.hash, entry_name(&s.container).unwrap_or("?")))
            .collect();
        named.join(", ")
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(live) = self.live_reload.get_mut().unwrap_or_else(|e| e.into_inner()).1.take() {
            bury(live);
        }
    }
}

/// What a remake job ([`Pending::remake_of`]) makes again and for which reload.
struct Remake {
    target: Arc<Pending>,
    reload: u64,
    remakes: Arc<Remakes>,
}

/// Whether a host pipeline made for reload `offered` takes the place of
/// one made for reload `installed` (0: the first, made before any reload).
fn newer(installed: u64, offered: u64) -> bool {
    offered >= installed
}

/// What identifies a title pipeline across runs: its shaders, by stage and
/// container hash, and all its graphics state holds.
pub(crate) fn key_of<'a>(shaders: impl Iterator<Item = (&'a str, &'a str)>, graphics: Option<&GraphicsState>) -> String {
    let mut key = blake3::Hasher::new();
    for (stage, hash) in shaders {
        key.update(stage.as_bytes());
        key.update(hash.as_bytes());
    }
    key.update(graphics.map(|g| g.describe()).unwrap_or_default().as_bytes());
    key.finalize().to_hex()[..32].to_owned()
}

/// The title's name of a shader (`PS_<name>_<hash>_Wrapped`), as its
/// container holds it (diagnostics).
#[cfg(feature = "diagnostics")]
fn entry_name(container: &[u8]) -> Option<&str> {
    const END: &[u8] = b"_Wrapped";
    let end = container.windows(END.len()).position(|w| w == END)? + END.len();
    let start = container[..end]
        .iter()
        .rposition(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
        .map_or(0, |i| i + 1);
    std::str::from_utf8(&container[start..end]).ok()
}

/// A draw or dispatch with `p` was dropped while it was being made
/// (diagnostics): its first such drop is said at once, with the shaders'
/// names; how many there were, and in which frames, when it is made. (The
/// frame lines' counts of drops by reason cover one second in five.)
#[cfg(feature = "diagnostics")]
pub(crate) fn note_dropped(p: &Pending) {
    let frame = crate::frame::current();
    let mut dropped = p.dropped.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((count, _, last)) = dropped.as_mut() {
        *count += 1;
        *last = frame;
        return;
    }
    *dropped = Some((1, frame, frame));
    drop(dropped);
    tracing::debug!(
        frame,
        lasting = p.lasting(),
        shaders = %p.named(),
        "pipeline: a draw or dispatch dropped while it is being made (the first with this pipeline)"
    );
}

/// Why a pipeline has no host pipeline (diagnostics): its shaders that do
/// not translate, else "refused" or "being made"; `None` if it has one.
#[cfg(feature = "diagnostics")]
pub(crate) fn missing(p: &Pending) -> Option<String> {
    if p.live().is_some() {
        return None;
    }
    match p.made.get() {
        Some(Some(_)) => None,
        None => Some("being made".into()),
        Some(None) => {
            let failed: Vec<String> = p
                .shaders
                .iter()
                .filter(|s| matches!(s.translated.get(), Some(None)))
                .map(|s| format!("{} {}", s.stage, s.hash))
                .collect();
            Some(if failed.is_empty() {
                format!("refused {:?}", p.shaders)
            } else {
                failed.join(" + ")
            })
        }
    }
}

/// Graphics pipelines kept for the draws that asked for them, compute
/// pipelines (all kept), and the graphics pipelines released as soon as
/// made because nothing had asked ([`Pending::make`]).
static KEPT_FOR_DRAWS: AtomicU64 = AtomicU64::new(0);
static KEPT_COMPUTE: AtomicU64 = AtomicU64::new(0);
static RELEASED: AtomicU64 = AtomicU64::new(0);

/// Signalled whenever a worker has made a pipeline.
static DONE: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

/// Waiting allowed per title frame, over all threads.
const WAIT_BUDGET: Duration = Duration::from_millis(500);

/// Pipelines queued and not made yet.
static WAITING: AtomicU64 = AtomicU64::new(0);

/// Pipelines queued and not made yet (for the frame line).
pub(crate) fn waiting() -> u64 {
    WAITING.load(Ordering::Relaxed)
}

/// The host pipeline if it is made (or is made within the frame's budget);
/// queues it on first use.
pub(crate) fn ready(p: &Arc<Pending>) -> Option<Handle<'_>> {
    let frame = crate::frame::current();
    if p.asked.load(Ordering::Relaxed) == u64::MAX
        && p.asked.compare_exchange(u64::MAX, frame, Ordering::Relaxed, Ordering::Relaxed).is_ok()
        && let Some(base) = &p.base
    {
        // The next start makes the variant with its pipeline ([`listed`]).
        super::created::note_quad(&base.key);
    }
    // Made again with code a live reload put in use: in place of the first.
    if let Some(live) = p.live() {
        return live.acquire(|| p.build()).map(Handle::Shared);
    }
    if p.made.get().is_none() {
        start(p, REQUESTED);
        if waits_for_all() {
            wait_for(p, frame);
        } else {
            wait(p, frame);
            if p.made.get().is_none() && p.lasting() && p.asked.load(Ordering::Relaxed) == frame {
                wait_lasting(p, frame);
            }
        }
    }
    match p.made.get()?.as_ref()? {
        Stored::Fixed(host) => Some(Handle::Borrowed(host)),
        slot => slot.acquire(|| p.build()).map(Handle::Shared),
    }
}

/// Whether a draw or dispatch whose pipeline is being made waits for it,
/// however long that takes: nothing is dropped for a pipeline that is
/// being made. On where the title's watchdog can be fed
/// ([`feed_watchdog_at`]: this build of the title); otherwise the frame's
/// budget ([`wait`]) and the waits past it ([`wait_lasting`]).
///
/// Two cold runs dropped the first frames of work the title
/// sets up once and then carries from frame to frame (hair strands, the
/// sky's and the lights' caches), and stayed wrong minutes after every
/// pipeline was made (hair broken, the scene darker); a warm run,
/// same build, dropped almost nothing and was right. A warm run's late
/// pipeline is rare (18 first drops in all of it) and costs one load or
/// compile (a tenth of a second mostly; graphics ones are made on the
/// waiting thread), so it is waited for too.
fn waits_for_all() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = HEARTBEAT.load(Ordering::Relaxed) != 0;
        tracing::info!(
            on,
            "pipelines: draws and dispatches wait for every pipeline being made, however long (where the title's \
             watchdog is fed)"
        );
        on
    })
}

/// The title's watchdog heartbeat (0: not known for this build).
static HEARTBEAT: AtomicUsize = AtomicUsize::new(0);

/// The title's watchdog heartbeat is at `at` (`starrock_loader::watchdog_heartbeat`).
pub(crate) fn feed_watchdog_at(at: usize) {
    HEARTBEAT.store(at, Ordering::Relaxed);
    feeder();
}

/// Whether the watchdog is fed for the whole run and not only while a title
/// thread waits for a pipeline: with GPU-based validation on
/// (`STARROCK_D3D12_GBV` with the debug layer; `crate::host`). Validation
/// patches every shader, a pipeline's first use then takes a third of a
/// second to a second with no title thread in [`wait_for`], and the
/// world's first frame outlasts the watchdog's 30 seconds (one run
/// was ended by the watchdog). A frame's time under validation
/// says nothing the watchdog should judge.
fn feeds_always() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var_os("STARROCK_D3D12_DEBUG").is_some()
            && std::env::var_os("STARROCK_D3D12_GBV").is_some()
    })
}

/// Title threads waiting in [`wait_for`] now.
static IN_WAIT: AtomicU64 = AtomicU64::new(0);

/// A stretch of time in which title threads waited for pipelines
/// ([`wait_for`]), from the first wait to the last one's end with less
/// than a second between waits.
struct Episode {
    began: Instant,
    frame: u64,
    /// Library loads and compiles so far when it began, and those made by
    /// title threads ([`MADE_HERE`]).
    made: u64,
    here: u64,
    waits: u64,
    longest: Duration,
    /// When the last wait ended (`None` while one is under way).
    ended: Option<Instant>,
    /// When it was last said while under way ([`tell_episode`]).
    told: Option<Instant>,
}

static EPISODE: Mutex<Option<Episode>> = Mutex::new(None);

/// Library loads and compiles so far.
fn made_so_far() -> u64 {
    super::blobs::MADE.load(Ordering::Relaxed) + super::blobs::LOADED.load(Ordering::Relaxed)
}

/// Episodes under a second, and their milliseconds (said in the
/// "host pipelines: all made" line).
static SHORT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Waits for `p` until it is made: on this thread if no worker has taken
/// it, else until the worker is done. The watchdog is fed meanwhile
/// ([`feeder`]).
///
/// A compute pipeline is made here too, not put at the front of the queue
/// for a worker: in one cold run a thread that waited hid the title's next
/// dispatch, so one pipeline was made at a time (240 compute
/// pipelines, one or two in flight, 7 of the 8 workers idle). With every
/// pipeline queued at creation ([`created`]) the workers are all busy, and
/// a pipeline put at the front waited for one of them to come free; made
/// here, the title's next need is a compiler of its own beside the
/// workers. (The budgeted waits leave compute to the workers: a compile
/// can take many seconds, and those waits can end.)
fn wait_for(p: &Arc<Pending>, frame: u64) {
    let _zone = starrock_tracy::zone!("pipeline: wait until made", "{}", p.key);
    feeder();
    if IN_WAIT.fetch_add(1, Ordering::Relaxed) == 0 {
        let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
        match episode.as_mut() {
            Some(e) => e.ended = None,
            None => {
                *episode = Some(Episode {
                    began: Instant::now(),
                    frame,
                    made: made_so_far(),
                    here: MADE_HERE.load(Ordering::Relaxed),
                    waits: 0,
                    longest: Duration::ZERO,
                    ended: None,
                    told: None,
                })
            }
        }
    }
    let started = Instant::now();
    if claim(p) {
        let _noted = crate::stall::doing(crate::stall::Doing::PipelineMake, frame);
        make_here(p);
    } else {
        let _noted = crate::stall::doing(crate::stall::Doing::PipelineWait, frame);
        let (lock, done) = &DONE;
        let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut said = Duration::from_secs(60);
        while p.made.get().is_none() {
            held = done.wait_timeout(held, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner()).0;
            if started.elapsed() >= said {
                said *= 2;
                tracing::warn!(
                    s = started.elapsed().as_secs(),
                    being_made = waiting(),
                    shaders = ?p.shaders,
                    "pipeline: a draw or dispatch is still waiting for it"
                );
            }
        }
    }
    let waited = started.elapsed();
    // At 60 fps this one wait alone would cost at least three frames.
    if waited >= Duration::from_millis(50) && p.made.get().is_some_and(Option::is_some) {
        super::measured::note(&p.key);
    }
    let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(e) = episode.as_mut() {
        e.waits += 1;
        e.longest = e.longest.max(waited);
        if IN_WAIT.fetch_sub(1, Ordering::Relaxed) == 1 {
            e.ended = Some(Instant::now());
        }
    } else {
        IN_WAIT.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Ends the episode if no wait is under way and the last ended a second
/// ago or more: said in a line if it took a second or more.
fn end_episode() {
    let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(e) = episode.as_ref() else { return };
    let Some(ended) = e.ended else { return };
    if IN_WAIT.load(Ordering::Relaxed) != 0 || ended.elapsed() < Duration::from_secs(1) {
        return;
    }
    let took = ended.duration_since(e.began);
    if took >= Duration::from_secs(1) {
        tracing::info!(
            frames_begun_meanwhile = crate::frame::current().saturating_sub(e.frame),
            first_frame = e.frame,
            s = format_args!("{:.1}", took.as_secs_f64()),
            pipelines_made_meanwhile = made_so_far().saturating_sub(e.made),
            made_by_title_threads = MADE_HERE.load(Ordering::Relaxed).saturating_sub(e.here),
            waits = e.waits,
            longest_s = format_args!("{:.1}", e.longest.as_secs_f64()),
            still_being_made = waiting(),
            "pipelines: title threads waited for pipelines being made"
        );
    } else {
        SHORT[0].fetch_add(1, Ordering::Relaxed);
        SHORT[1].fetch_add(took.as_millis() as u64, Ordering::Relaxed);
    }
    *episode = None;
}

/// Says an episode under way every 30 s (its end is said by
/// [`end_episode`]; in one run it never ended, and no single wait reached
/// the minute that [`wait_for`] warns at): how long so far, the pipelines
/// made meanwhile (by anyone: loaded or compiled), and who is making what.
fn tell_episode() {
    const EVERY: Duration = Duration::from_secs(30);
    let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(e) = episode.as_mut() else { return };
    if e.told.unwrap_or(e.began).elapsed() < EVERY {
        return;
    }
    e.told = Some(Instant::now());
    let workers = WORKERS.load(Ordering::Relaxed);
    let busy = BUSY.load(Ordering::Relaxed);
    tracing::debug!(
        s = e.began.elapsed().as_secs(),
        first_frame = e.frame,
        frames_begun_meanwhile = crate::frame::current().saturating_sub(e.frame),
        pipelines_made_meanwhile = made_so_far().saturating_sub(e.made),
        made_by_title_threads = MADE_HERE.load(Ordering::Relaxed).saturating_sub(e.here),
        waits_ended = e.waits,
        title_threads_waiting = IN_WAIT.load(Ordering::Relaxed),
        title_threads_making = HERE_NOW.load(Ordering::Relaxed),
        workers_making = busy,
        workers_idle = workers.saturating_sub(busy),
        being_made = waiting(),
        "pipelines: title threads are waiting for pipelines being made (every 30 s while it lasts)"
    );
}

/// Starts, once, the thread that feeds the title's watchdog twice a second
/// while pipelines are queued or being made ([`WAITING`]) or a title thread
/// waits for one, or all the time ([`feeds_always`]) (its heartbeat changes,
/// as when the title advances: the watchdog ends the title after 30 seconds
/// without a change), and ends the wait episodes ([`end_episode`]).
///
/// While the queue is not empty, and not only while a title thread waits
/// in here: at its start the title maps its memory pool for some hundred
/// frames' worth of time without ending a frame, in no call of ours, and
/// that stretch grows with what the workers compile beside it (2.3 s with
/// every pipeline loaded from its blob in one run; with the blobs refused
/// and compiled anew, 88 s in another, and three more were ended by
/// the watchdog 30 s into it with no wait of ours under way).
fn feeder() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new().name("starrock-watchdog-feed".into()).spawn(|| {
            let mut fed = false;
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let at = HEARTBEAT.load(Ordering::Relaxed);
                if at != 0
                    && (WAITING.load(Ordering::Relaxed) != 0
                        || IN_WAIT.load(Ordering::Relaxed) != 0
                        || AT_PHASES.load(Ordering::Relaxed)
                        || feeds_always())
                {
                    // SAFETY: the heartbeat of this build of the title
                    // (`starrock_loader::watchdog_heartbeat`), an aligned
                    // 8-byte value in its mapped data; the title only
                    // stores times there and compares them.
                    unsafe { (*(at as *const AtomicU64)).fetch_add(1, Ordering::Relaxed) };
                    FEEDS.fetch_add(1, Ordering::Relaxed);
                    if !fed {
                        fed = true;
                        if feeds_always() {
                            tracing::info!("title's watchdog: fed for the whole run (GPU-based validation is on)");
                        } else {
                            tracing::info!("title's watchdog: fed while pipelines are being made");
                        }
                    }
                }
                end_episode();
                tell_episode();
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "title's watchdog: no thread to feed it");
        }
    });
}

/// Times the watchdog was fed ([`feeder`]).
static FEEDS: AtomicU64 = AtomicU64::new(0);

/// The waits past the frame's budget ([`wait_lasting`]) go only to work
/// the title asks for once (as first made they did not):
///
/// - Only in the frame a pipeline is first asked for. A program the title
///   runs every frame asks again in the next one and loses one frame's
///   output; one it runs once has no next frame. At world entry in one cold run
///   753 pipelines' lasting work and 562 others
///   were dropped in one frame; "made after drops" showed most of them
///   running every frame (CS_ComputeImposterTransform: 16,294 dispatches
///   dropped over 54 frames), and 15 of the 17 waits were lost, at
///   4 s a frame, until the 60 s the run had were gone.
/// - The pipeline waited for goes to the front of the queue: it waited
///   behind the 1,145 asked for before it, which a 4 s wait cannot outlast.
/// - In place of 60 s per run: waits bank a quarter of the time that
///   passes, up to this, so later once-work (a character baked as it
///   streams in) still finds some, and frames are held for no more than a
///   quarter of any long stretch.
const LASTING_BANK: Duration = Duration::from_secs(8);

/// Puts `p`, asked for and not taken by a worker yet, at the front of the queue.
fn bump(p: &Arc<Pending>) {
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if p.queue_state.load(Ordering::Relaxed) == REQUESTED {
        // The entry further back is passed over once a worker has taken it.
        queue.requested.push_front(p.clone());
    }
}

/// A draw or dispatch keeps what it would write when its pipeline is still
/// being made:
///
/// - A graphics pipeline no worker has taken yet is made by the title's
///   thread that waits for it, within the frame's wait ([`wait`]), not
///   behind the queued ones. In one run the workers were
///   at the compute programs a change had made new (1,757 queued), and the
///   decoration bake's first draw (`PS_BakeDecorations`) waited
///   its 500 ms for one of them to come free and was dropped: its pipeline
///   was made 0.8 s after its first bind, the driver's part in 11 ms.
///   Graphics pipelines took a driver at most 2.1 s in those runs
///   (90% under 0.45 s); compute pipelines up to 14 s (90% under 2.6 s),
///   and are left to the workers.
/// - A draw or dispatch whose loss lasts ([`Pending::lasting`]) waits on
///   past the frame's wait ([`wait_lasting`]).
///
/// Takes `p` from the queue for the calling thread to make, if it is queued
/// and no worker has taken it ([`Queue::pop`] passes it over then); whether
/// it did.
fn claim(p: &Pending) -> bool {
    let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    let state = p.queue_state.load(Ordering::Relaxed);
    if state != QUEUED && state != REQUESTED {
        return false;
    }
    p.queue_state.store(MAKING, Ordering::Relaxed);
    true
}

/// Makes `p` on this thread ([`claim`]ed): counted as a worker counts it,
/// and the last one made says the queue ran out as a worker would (in one run
/// title threads made the last ones of world entry, and the "all
/// made" line after it never came).
fn make_here(p: &Pending) {
    HERE_NOW.fetch_add(1, Ordering::Relaxed);
    p.make();
    HERE_NOW.fetch_sub(1, Ordering::Relaxed);
    MADE_HERE.fetch_add(1, Ordering::Relaxed);
    finished();
}

/// Pipelines made by the title's threads that waited for them ([`claim`]).
static MADE_HERE: AtomicU64 = AtomicU64::new(0);
/// Title threads making a pipeline now ([`make_here`]), workers making one
/// now, and workers started ([`workers`]).
static HERE_NOW: AtomicU64 = AtomicU64::new(0);
static BUSY: AtomicU64 = AtomicU64::new(0);
static WORKERS: AtomicU64 = AtomicU64::new(0);

/// What all of a frame's waits past its budget may take ([`wait_lasting`]).
const LASTING_FRAME: Duration = Duration::from_secs(4);

/// Waits on for `p` after the frame's budget ([`wait`]) when what its draw
/// or dispatch writes would be lost for good: up to [`LASTING_FRAME`] for
/// all of a frame's such waits together, and what is banked
/// ([`LASTING_BANK`]), so no frame is held anywhere near the title's watchdog (about 30 s
/// without its main thread advancing, `starrock-loader` `hooks`). A compute
/// pipeline is waited for, not made here: one can take a driver many
/// seconds, and a wait can end.
fn wait_lasting(p: &Arc<Pending>, frame: u64) {
    let _zone = starrock_tracy::zone!("pipeline: wait past the frame's budget");
    /// The frame `frame_spent` is of; what was taken of it; what is
    /// banked ([`LASTING_BANK`]) and when that was last counted.
    struct Spent {
        frame: u64,
        frame_spent: Duration,
        bank: Option<(Duration, Instant)>,
    }
    static SPENT: Mutex<Spent> = Mutex::new(Spent {
        frame: u64::MAX,
        frame_spent: Duration::ZERO,
        bank: None,
    });
    let left = {
        let mut spent = SPENT.lock().unwrap_or_else(|e| e.into_inner());
        if spent.frame != frame {
            (spent.frame, spent.frame_spent) = (frame, Duration::ZERO);
        }
        let now = Instant::now();
        let (banked, at) = spent.bank.unwrap_or((LASTING_BANK, now));
        let room = (banked + now.duration_since(at) / 4).min(LASTING_BANK);
        spent.bank = Some((room, now));
        let left = LASTING_FRAME.saturating_sub(spent.frame_spent).min(room);
        spent.frame_spent += left;
        if let Some((banked, _)) = spent.bank.as_mut() {
            *banked = banked.saturating_sub(left);
        }
        left
    };
    if left.is_zero() {
        return;
    }
    let started = Instant::now();
    if !p.computes() && claim(p) {
        make_here(p);
    } else {
        bump(p);
        until_made(p, left);
    }
    let waited = started.elapsed().min(left);
    {
        let mut spent = SPENT.lock().unwrap_or_else(|e| e.into_inner());
        if spent.frame == frame {
            spent.frame_spent = spent.frame_spent.saturating_sub(left - waited);
        }
        if let Some((banked, _)) = spent.bank.as_mut() {
            *banked = (*banked + (left - waited)).min(LASTING_BANK);
        }
    }
    let kept = p.made.get().is_some();
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        tracing::debug!(
            frame,
            ms = waited.as_millis() as u64,
            kept,
            "pipeline: a draw or dispatch whose loss would last waited for it past the frame's budget (the first)"
        );
    });
    KEPT[usize::from(!kept)].fetch_add(1, Ordering::Relaxed);
    KEPT_MS.fetch_add(waited.as_millis() as u64, Ordering::Relaxed);
}

/// Waits past the frames' budgets ([`wait_lasting`]) that ended with the
/// pipeline made, and those that did not; and their milliseconds.
static KEPT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static KEPT_MS: AtomicU64 = AtomicU64::new(0);

/// Waits until `p` is made or `left` has passed.
fn until_made(p: &Pending, left: Duration) {
    let started = Instant::now();
    let (lock, done) = &DONE;
    let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
    while p.made.get().is_none() {
        let rest = left.saturating_sub(started.elapsed());
        if rest.is_zero() {
            break;
        }
        held = done.wait_timeout(held, rest).unwrap_or_else(|e| e.into_inner()).0;
    }
}

/// The key of the quad mask variant of the pipeline with `key`.
pub(super) fn quad_key(key: &str) -> String {
    blake3::hash(format!("{key} quad mask").as_bytes()).to_hex()[..32].to_owned()
}

/// Title pipelines by key: the title's creation of one the list named
/// gets the one queued or made already, and so does a second creation of
/// the same.
static SHARED: Mutex<Option<HashMap<String, Arc<Pending>>>> = Mutex::new(None);

/// The one pipeline with `p`'s key.
pub(crate) fn shared(p: Pending) -> Arc<Pending> {
    let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    shared.get_or_insert_with(HashMap::new).entry(p.key.clone()).or_insert_with(|| Arc::new(p)).clone()
}

/// Hands `p` to the workers unless it is queued or made, or one of its
/// shaders is skipped (`STARROCK_SKIP_PIPELINES`).
fn queue(p: &Arc<Pending>) -> bool {
    // One made and released already has its blob: its first draw makes it.
    if p.warmed.load(Ordering::Relaxed) {
        return false;
    }
    if p.shaders.is_empty() || super::skipped_shader(&p.shaders).is_some() { return false; }
    let measured = super::measured::previous();
    let opening = super::opening::previous();
    if let Some(profile) = measured {
        let early_compute = p.computes() && opening.is_none_or(|keys| keys.contains(&p.key));
        if !early_compute && !p.matches_measurement(&profile.keys, &profile.stages) {
            if let Some(tier @ (Tier::Loading | Tier::Background)) = profile.tier(&p.key) {
                if workers() {
                    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
                    let loading = AT_PHASES.load(Ordering::Relaxed);
                    // The timings describe a *cached* driver load. Before play, warm cheap
                    // graphics that might still need their expensive first compilation.
                    // make() skips an existing blob and releases a newly warmed one.
                    if tier == Tier::Background && !p.computes() && (holding_input() || loading) {
                        if p.queue_state.load(Ordering::Relaxed) == NOT_QUEUED {
                            p.queue_state.store(QUEUED, Ordering::Relaxed);
                            queue.cold_checks.push_back(p.clone());
                            PEAK.fetch_max(WAITING.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
                            AVAILABLE.notify_one();
                            return true;
                        }
                        return false;
                    }
                    if tier != Tier::Loading || !loading {
                        return queue.defer(p, tier);
                    }
                }
                start(p, QUEUED);
                return true;
            }
        }
    }
    // Preserve the existing policy for creations without a timing measurement.
    if p.computes() && HEARTBEAT.load(Ordering::Relaxed) != 0 && waits_for_all()
        && !p.prepare_at_creation(opening, measured)
    {
        return false;
    }
    start(p, QUEUED);
    true
}

/// At the title's creation of a pipeline: the one with its key, queued for
/// the workers. The first creation starts the listed ones ([`listed`]).
pub(crate) fn created(p: Pending) -> Arc<Pending> {
    static LISTED: std::sync::Once = std::sync::Once::new();
    LISTED.call_once(listed);
    CREATED[usize::from(p.computes())].fetch_add(1, Ordering::Relaxed);
    let p = shared(p);
    queue(&p);
    p
}

/// Queues every pipeline the list of earlier runs names
/// (`super::created`), on a thread of its own, and starts the progress
/// ([`progress`]). The title creates its first pipelines in its first
/// seconds, before its menu; from then the workers have the whole set, the
/// second batch included, which the title itself creates only when its
/// world loads.
///
/// With each listed pipeline the quad mask variant ([`Pending::quad_of`])
/// if it draws to a target set a variant was drawn with. The title sets a
/// quad sample mask for the fading draws of its G-buffer draw lists, LOD
/// cross-fades and entity alpha, and one title pipeline serves its masked
/// and unmasked draws:
/// which pipelines fade is said only at the draw, but a creation
/// says what it draws to. In one run 382 of the 451 pipelines with a
/// variant drew to the two six-target sets, which 6,924 of the listed
/// creations do.
fn listed() {
    HOLD.store(true, Ordering::Relaxed);
    let spawned = std::thread::Builder::new().name("starrock-pipelines-listed".into()).spawn(|| {
        let began = Instant::now();
        let list = super::created::list();
        let containers = super::created::containers();
        let with_variant = super::created::quads();
        let target_sets = super::created::quad_targets(&list, &with_variant);
        let [mut queued, mut variants, mut without_shader] = [0u64; 3];
        for listed in &list {
            let shaders: Option<Vec<Arc<Shader>>> = listed
                .shaders
                .iter()
                .map(|(stage, hash)| containers.get(hash).map(|container| super::shader(stage, container)))
                .collect();
            let Some(shaders) = shaders else {
                without_shader += 1;
                continue;
            };
            let graphics = listed.graphics();
            let variant = graphics.as_ref().is_some_and(|g| target_sets.contains(&g.target_set()));
            let p = shared(Pending::new(shaders, graphics));
            queued += u64::from(queue(&p));
            if variant {
                queue(&shared(Pending::quad_of(&p)));
                variants += 1;
            }
        }
        tracing::info!(
            listed = list.len(),
            queued,
            quad_mask_variants = variants,
            their_target_sets = target_sets.len(),
            without_a_stored_shader = without_shader,
            ms = began.elapsed().as_millis() as u64,
            "pipelines: those of the title's creations in earlier runs are queued"
        );
        LISTED_QUEUED.store(true, Ordering::Relaxed);
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "pipelines: no thread to queue the listed ones");
        LISTED_QUEUED.store(true, Ordering::Relaxed);
    }
    progress();
}

/// Whether [`listed`] has queued all it had.
static LISTED_QUEUED: AtomicBool = AtomicBool::new(false);

/// Whether the title is kept at its menu ([`holding_input`]).
static HOLD: AtomicBool = AtomicBool::new(false);

/// Whether the title gets no input yet: from its first creation of a
/// pipeline until the workers' queue has been empty for [`HOLD_EMPTY`]
/// with the listed pipelines queued. The title's menu shows and its world
/// does not start; the menu's own first batch is created within 4 s of
/// the first creation (58,003 graphics pipelines), far
/// faster than the workers make it, so a queue that long empty has no
/// more coming before a button is pressed. Held once: the pipelines the title creates
/// later (the second batch of a first run, with no list; tens in play)
/// are made beside the title.
pub fn holding_input() -> bool {
    HOLD.load(Ordering::Relaxed)
}

const HOLD_EMPTY: Duration = Duration::from_secs(3);

/// Whether the title stands in [`wait_until_all_made`] (its watchdog is
/// fed meanwhile, [`feeder`]).
static AT_PHASES: AtomicBool = AtomicBool::new(false);

/// Returns when no pipeline is queued or being made: called on the
/// title's thread where the title itself waits for all its pipeline jobs,
/// at the end of the routine that builds its render phases
/// (`frame_render_phases_create`).
/// That routine's constructors create the
/// title's second batch, some 23,500 pipelines, after the start is
/// pressed, and then wait with no limit for the console's compiles; here
/// a creation returns at once, so that wait is over at once and the world
/// started 23 s later with the batch still being made. In a run whose
/// list named the batch ([`listed`]) the queue is empty by then, and this
/// returns at once; in a first run the title stands on its loading screen
/// until the batch is made, the count at the top ([`progress`]).
pub fn wait_until_all_made() {
    let began = Instant::now();
    let waiting = WAITING.load(Ordering::Relaxed);
    feeder();
    {
        let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        AT_PHASES.store(true, Ordering::Relaxed);
        let promoted = queue.promote_loading();
        WAITING.fetch_add(promoted, Ordering::Relaxed);
        AVAILABLE.notify_all();
    }
    while WAITING.load(Ordering::Relaxed) > 0 {
        std::thread::sleep(Duration::from_millis(50));
    }
    AT_PHASES.store(false, Ordering::Relaxed);
    tracing::info!(
        queued_at_its_start = waiting,
        ms = began.elapsed().as_millis() as u64,
        "pipelines: the title's render phases are built, it was held until every queued pipeline was made"
    );
}

/// Pipelines made of those ever queued (by workers and by title threads).
static FINISHED: AtomicU64 = AtomicU64::new(0);

/// One left the queue made.
fn finished() {
    FINISHED.fetch_add(1, Ordering::Relaxed);
    if WAITING.fetch_sub(1, Ordering::Relaxed) == 1 {
        say_drained();
    }
}

/// Starts the thread that shows the queue's progress at the top of the
/// picture while pipelines are being made (`crate::ui`), "made / of" and a
/// bar for the batch since the queue was last empty (while the title is held, and
/// later for a batch of [`SHOWN_FROM`] or more), and that ends the hold.
fn progress() {
    /// A batch smaller than this after the hold is not shown: a handful
    /// made in play would flash the bar.
    const SHOWN_FROM: u64 = 10;
    let spawned = std::thread::Builder::new().name("starrock-pipelines-progress".into()).spawn(|| {
        // What was finished when the batch began, and since when the queue is empty.
        let mut batch_from = FINISHED.load(Ordering::Relaxed);
        let mut empty_since: Option<Instant> = None;
        let mut shown: Option<(u64, u64, bool)> = None;
        let mut recorded = false;
        loop {
            std::thread::sleep(Duration::from_millis(250));
            // Observe ten seconds at 60 fps beyond the first world frame.
            // An exit at the menu cannot publish a partial opening.
            if !recorded && crate::capture::first_world_frame()
                .is_some_and(|first| crate::queue::presented().saturating_sub(first) >= 600)
            {
                recorded = true;
                let shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
                let keys = shared.as_ref().into_iter().flat_map(|map| map.values())
                    .filter(|p| p.computes() && p.asked.load(Ordering::Relaxed) != u64::MAX)
                    .map(|p| p.key.clone()).collect();
                drop(shared);
                super::opening::record(keys);
            }
            let waiting = WAITING.load(Ordering::Relaxed);
            let made = FINISHED.load(Ordering::Relaxed).saturating_sub(batch_from);
            let of = made + waiting;
            let hold = HOLD.load(Ordering::Relaxed);
            if waiting == 0 {
                let since = *empty_since.get_or_insert_with(Instant::now);
                if hold && LISTED_QUEUED.load(Ordering::Relaxed) && since.elapsed() >= HOLD_EMPTY {
                    HOLD.store(false, Ordering::Relaxed);
                    tracing::info!(made, measured_graphics_ready = MEASURED_READY.load(Ordering::Relaxed),
                        "pipelines: every queued one is made, the title gets its input");
                }
                if !HOLD.load(Ordering::Relaxed) {
                    batch_from = FINISHED.load(Ordering::Relaxed);
                    if shown.take().is_some() {
                        crate::ui::hide_progress();
                    }
                    continue;
                }
            } else {
                empty_since = None;
            }
            if (hold || of >= SHOWN_FROM) && shown != Some((made, of, hold)) {
                shown = Some((made, of, hold));
                crate::ui::show_progress(made, of, hold);
            }
        }
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "pipelines: no thread for their progress, the title is not held at its menu");
        HOLD.store(false, Ordering::Relaxed);
    }
}

/// Title pipelines created (with shaders): graphics and mesh, compute.
static CREATED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Previously slow graphics pipelines built ahead of their first draw and kept alive.
static MEASURED_READY: AtomicU64 = AtomicU64::new(0);

/// Waits for `p` while frame `frame` has budget left ([`WAIT_BUDGET`]).
///
/// The frame's budget is one for all threads together: a thread that
/// waits takes what is left of it and gives back what it did not use.
/// Counted only when a wait had ended, the budget was one per thread: each
/// of the title's five recording threads began its first wait of a frame
/// with nothing counted yet and waited the whole half second, 2.5 s of
/// waiting in every frame in which pipelines were being made (several runs:
/// "2504 ms waiting for pipelines" in each such frame).
fn wait(p: &Pending, frame: u64) {
    let _zone = starrock_tracy::zone!("pipeline: wait in the frame's budget");
    // The frame the budget belongs to, and what was waited of it (or is
    // taken by a thread waiting now).
    static SPENT: Mutex<(u64, Duration)> = Mutex::new((u64::MAX, Duration::ZERO));
    let left = {
        let mut spent = SPENT.lock().unwrap_or_else(|e| e.into_inner());
        if spent.0 != frame {
            *spent = (frame, Duration::ZERO);
        }
        let left = WAIT_BUDGET.saturating_sub(spent.1);
        spent.1 += left;
        left
    };
    if left.is_zero() {
        return;
    }
    let started = Instant::now();
    // (A graphics pipeline takes a driver well under the budget mostly;
    // one made here can take longer, and the frame's budget is spent then.)
    if !p.computes() && claim(p) {
        make_here(p);
    } else {
        until_made(p, left);
    }
    let waited = started.elapsed().min(left);
    {
        let mut spent = SPENT.lock().unwrap_or_else(|e| e.into_inner());
        // A frame that began meanwhile has its own budget.
        if spent.0 == frame {
            spent.1 = spent.1.saturating_sub(left - waited);
        }
    }
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(
        crate::copystat::C::PipelineWaitUs,
        started.elapsed().as_micros() as u64,
    );
}

/// Where a pipeline stands with the makers.
const NOT_QUEUED: u8 = 0;
/// Listed, or created by the title, and asked for by nothing yet.
const DEFERRED: u8 = 1;
const QUEUED: u8 = 2;
/// A draw or dispatch asks for it now ([`ready`]): ahead of the queued.
const REQUESTED: u8 = 3;
const MAKING: u8 = 4;

struct Queue {
    loading: VecDeque<Arc<Pending>>,
    background: VecDeque<Arc<Pending>>,
    queued: VecDeque<Arc<Pending>>,
    requested: VecDeque<Arc<Pending>>,
    cold_checks: VecDeque<Arc<Pending>>,
}

impl Queue {
    const fn new() -> Self {
        Self {
            loading: VecDeque::new(),
            background: VecDeque::new(),
            queued: VecDeque::new(),
            requested: VecDeque::new(),
            cold_checks: VecDeque::new(),
        }
    }

    // Deferred entries do not hold the menu. A draw can promote one immediately.
    fn defer(&mut self, p: &Arc<Pending>, tier: Tier) -> bool {
        if p.queue_state.load(Ordering::Relaxed) != NOT_QUEUED { return false; }
        let queue = match tier {
            Tier::Loading => &mut self.loading,
            Tier::Background => &mut self.background,
            Tier::Startup => return false,
        };
        p.queue_state.store(DEFERRED, Ordering::Relaxed);
        let wake = queue.is_empty();
        queue.push_back(p.clone());
        if wake { AVAILABLE.notify_all(); }
        true
    }

    fn promote_loading(&mut self) -> u64 {
        let mut count = 0;
        while let Some(p) = self.loading.pop_front() {
            if p.queue_state.load(Ordering::Relaxed) == DEFERRED && self.push(&p, QUEUED) == Some(true) {
                count += 1;
            }
        }
        count
    }

    fn pop_deferred(&mut self) -> Option<Arc<Pending>> {
        for queue in [&mut self.loading, &mut self.background] {
            while let Some(p) = queue.pop_front() {
                if p.queue_state.load(Ordering::Relaxed) == DEFERRED {
                    p.queue_state.store(MAKING, Ordering::Relaxed);
                    return Some(p);
                }
            }
        }
        None
    }

    /// Queues a pipeline, or puts a queued one among those asked for.
    /// Returns whether it is new to the queue, or `None` if nothing changed.
    fn push(&mut self, p: &Arc<Pending>, priority: u8) -> Option<bool> {
        let prev = p.queue_state.load(Ordering::Relaxed);
        if prev >= priority {
            return None;
        }
        p.queue_state.store(priority, Ordering::Relaxed);
        if priority == REQUESTED {
            self.requested.push_back(p.clone());
        } else {
            self.queued.push_back(p.clone());
        }
        Some(prev <= DEFERRED)
    }

    fn pop(&mut self) -> Option<Arc<Pending>> {
        // A requested entry can have been claimed by a title thread ([`claim`]).
        let requested = std::iter::from_fn(|| self.requested.pop_front())
            .find(|p| p.queue_state.load(Ordering::Relaxed) == REQUESTED);
        // A queued entry can have been asked for since, and claimed.
        let p = requested.or_else(|| {
            std::iter::from_fn(|| self.queued.pop_front()).find(|p| p.queue_state.load(Ordering::Relaxed) == QUEUED).or_else(|| {
                std::iter::from_fn(|| self.cold_checks.pop_front()).find(|p| p.queue_state.load(Ordering::Relaxed) == QUEUED)
            })
        })?;
        p.queue_state.store(MAKING, Ordering::Relaxed);
        Some(p)
    }
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue::new());
static AVAILABLE: Condvar = Condvar::new();

/// Queues `p`, or puts it ahead of the queued for a draw that asks. Queue
/// changes and worker claims happen under the same lock.
fn start(p: &Arc<Pending>, priority: u8) {
    // An ask looks under the lock ([`Queue::push`]): a worker may be about
    // to release the pipeline it is making ([`Pending::make`]).
    if priority != REQUESTED && p.queue_state.load(Ordering::Relaxed) >= priority {
        return;
    }
    if !workers() {
        if p.queue_state.swap(MAKING, Ordering::Relaxed) == NOT_QUEUED {
            p.make();
        }
        return;
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(new) = queue.push(p, priority) {
        if new {
            PEAK.fetch_max(WAITING.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
        }
        AVAILABLE.notify_one();
    }
}

// One speculative build per eight steady frames. Only one worker consumes
// the credit. A late frame clears it, and real draws never need credit.
static SMOOTH_FRAMES: AtomicU8 = AtomicU8::new(0);
pub(crate) fn presented(elapsed_us: u32, baseline_us: u32) {
    // Allow stable 30 FPS and capped games while backing off when a frame spikes.
    let budget = (baseline_us + baseline_us / 5).clamp(16_667, 40_000);
    if elapsed_us > budget {
        SMOOTH_FRAMES.store(0, Ordering::Relaxed);
    } else {
        let _ = SMOOTH_FRAMES.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < 8).then_some(n + 1));
    }
}

fn next(background_worker: bool) -> Arc<Pending> {
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(p) = queue.pop() {
            return p;
        }
        if background_worker && (!queue.loading.is_empty() || !queue.background.is_empty()) {
            if !holding_input() && !AT_PHASES.load(Ordering::Relaxed) && WAITING.load(Ordering::Relaxed) == 0
                && SMOOTH_FRAMES.compare_exchange(8, 0, Ordering::Relaxed, Ordering::Relaxed).is_ok()
                && let Some(p) = queue.pop_deferred()
            {
                WAITING.fetch_add(1, Ordering::Relaxed);
                return p;
            }
            queue = AVAILABLE.wait_timeout(queue, Duration::from_millis(100)).unwrap_or_else(|e| e.into_inner()).0;
        } else {
            queue = AVAILABLE.wait(queue).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// How many workers make pipelines: three quarters of the logical
/// processors, 2 to 24. A worker is busy for the whole of a compile (the
/// driver's compiler runs on the calling thread), and the whole set is
/// made while the title stands at its menu ([`holding_input`]), where it
/// has little to do itself. On a 32-thread PC (16 cores) the
/// driver's compiles run side by side, at a cost each: the 176 compute
/// pipelines over 0.2 s that one run made one or two at a time took 344 s
/// there, 427 s with eight in flight (1.24 times as long each)
/// and 710 s with 24 (an offline warm of that time on an empty cache, our
/// translation on the same threads, 2.06 times): 8 / 1.24 = 6.5 and
/// 24 / 2.06 = 11.7 compiles' worth at once. Offline, 32 threads made the
/// 83,579 listed pipelines anew in 253 s.
fn worker_count() -> usize {
    let logical = std::thread::available_parallelism().map_or(4, |n| n.get());
    let workers = (logical * 3 / 4).clamp(2, 24);
    tracing::info!(workers, "host pipeline workers: started");
    workers
}

/// Starts the workers ([`worker_count`]) on first use.
fn workers() -> bool {
    static RUNNING: OnceLock<bool> = OnceLock::new();
    *RUNNING.get_or_init(|| {
        let mut running = false;
        let workers = worker_count();
        for i in 0..workers {
            let spawned = std::thread::Builder::new()
                .name(format!("starrock-pipelines-{i}"))
                .spawn(move || {
                    // Below the title's own threads (loading, recording).
                    // SAFETY: a plain call on our own thread.
                    unsafe {
                        use windows::Win32::System::Threading::*;
                        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                    }
                    loop {
                        let asked = Instant::now();
                        let p = next(i == 0);
                        let began = Instant::now();
                        BUSY.fetch_add(1, Ordering::Relaxed);
                        p.make();
                        BUSY.fetch_sub(1, Ordering::Relaxed);
                        let ns = |d: Duration| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
                        WORKER_NS[0].fetch_add(ns(began - asked), Ordering::Relaxed);
                        WORKER_NS[1].fetch_add(ns(began.elapsed()), Ordering::Relaxed);
                        finished();
                    }
                });
            if let Err(e) = spawned {
                tracing::warn!(error = %e, "host pipeline workers: one not started");
            } else {
                WORKERS.fetch_add(1, Ordering::Relaxed);
                running = true;
            }
        }
        running
    })
}

/// The workers' time since the start, in ns: waiting for a pipeline to
/// make, and making them (of which the translations' and the host's are
/// `TRANSLATION_NS` and the blobs' counts). Read by [`say_drained`].
static WORKER_NS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The most pipelines waiting at once since the workers last ran out.
static PEAK: AtomicU64 = AtomicU64::new(0);

/// The workers ran out of work: the "host pipelines: all made" line, after
/// a batch of 10 or more.
fn say_drained() {
    use super::blobs::{LOADED, MADE};
    if PEAK.swap(0, Ordering::Relaxed) >= 10 {
        tracing::debug!(
            made = MADE.load(Ordering::Relaxed),
            loaded = LOADED.load(Ordering::Relaxed),
            made_by_title_threads = MADE_HERE.load(Ordering::Relaxed),
            kept_for_draws = KEPT_FOR_DRAWS.load(Ordering::Relaxed),
            kept_compute = KEPT_COMPUTE.load(Ordering::Relaxed),
            released_unasked = RELEASED.load(Ordering::Relaxed),
            not_made_blob_on_disk = super::blobs::PASSED_OVER.load(Ordering::Relaxed),
            lasting_waits_kept = KEPT[0].load(Ordering::Relaxed),
            lasting_waits_lost = KEPT[1].load(Ordering::Relaxed),
            lasting_wait_ms = KEPT_MS.load(Ordering::Relaxed),
            created_graphics = CREATED[0].load(Ordering::Relaxed),
            created_compute = CREATED[1].load(Ordering::Relaxed),
            short_wait_episodes = SHORT[0].load(Ordering::Relaxed),
            short_wait_episode_ms = SHORT[1].load(Ordering::Relaxed),
            watchdog_feeds = FEEDS.load(Ordering::Relaxed),
            resident_gb = format_args!("{:.1}", crate::host::private_resident() as f64 / 1e9),
            workers_waiting_s = WORKER_NS[0].load(Ordering::Relaxed) / 1_000_000_000,
            workers_making_s = WORKER_NS[1].load(Ordering::Relaxed) / 1_000_000_000,
            translating_s = super::TRANSLATION_NS[0].load(Ordering::Relaxed) / 1_000_000_000,
            waiting_for_translations_s =
                super::TRANSLATION_NS[1].load(Ordering::Relaxed) / 1_000_000_000,
            "host pipelines: all made"
        );
    }
}

/// Host pipelines a live reload took out of use ([`Pending::put_live`]): the
/// frame and the time each was taken out. A draw or dispatch that found one
/// in use ([`ready`]) records with it until its call returns, and a list
/// that bound it holds the host's objects until it is reset
/// (`HostList::keep`); each is let go once [`GRAVE_FRAMES`] frames have
/// begun and [`GRAVE_TIME`] has passed since (or [`GRAVE_LONGEST`], for a
/// title whose frames are not counted), then dropped after the submissions
/// running then ([`crate::host::retire`]).
static GRAVE: Mutex<Vec<(u64, Instant, Arc<Stored>)>> = Mutex::new(Vec::new());
const GRAVE_FRAMES: u64 = 8;
const GRAVE_TIME: Duration = Duration::from_secs(2);
const GRAVE_LONGEST: Duration = Duration::from_secs(30);

fn bury(p: Arc<Stored>) {
    GRAVE.lock().unwrap_or_else(|e| e.into_inner()).push((crate::frame::current(), Instant::now(), p));
}

/// Whether a host pipeline taken out of use in frame `then`, `ago` ago, is
/// let go in frame `now` ([`GRAVE`]).
fn let_go(then: u64, now: u64, ago: Duration) -> bool {
    (now.saturating_sub(then) >= GRAVE_FRAMES && ago >= GRAVE_TIME) || ago >= GRAVE_LONGEST
}

/// Lets go of the host pipelines whose time in the grave is over
/// ([`GRAVE`]); how many are left there.
pub(crate) fn sweep_grave() -> usize {
    let now = crate::frame::current();
    let due: Vec<Arc<Stored>> = {
        let mut grave = GRAVE.lock().unwrap_or_else(|e| e.into_inner());
        let (due, keep): (Vec<_>, Vec<_>) =
            std::mem::take(&mut *grave).into_iter().partition(|(then, at, _)| let_go(*then, now, at.elapsed()));
        *grave = keep;
        due.into_iter().map(|(_, _, p)| p).collect()
    };
    for p in due {
        crate::host::retire(p);
    }
    GRAVE.lock().unwrap_or_else(|e| e.into_inner()).len()
}

/// The remakes a live reload queued ([`remake_with`]): how many are left,
/// made and put in use, and not made (refused by the host, or with no code to
/// make it from, as a quad mask variant of a replaced pixel program has
/// none): the one in use stays.
pub(crate) struct Remakes {
    counts: Mutex<[u64; 3]>,
    done: Condvar,
}

impl Remakes {
    fn new() -> Remakes {
        Remakes { counts: Mutex::new([0; 3]), done: Condvar::new() }
    }

    fn done(&self, kept: bool) {
        let mut counts = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        counts[0] = counts[0].saturating_sub(1);
        counts[if kept { 1 } else { 2 }] += 1;
        self.done.notify_all();
    }

    /// Waits until every one is made, or `longest` has passed: left, put in
    /// use, refused.
    pub(crate) fn wait(&self, longest: Duration) -> [u64; 3] {
        let began = Instant::now();
        let mut counts = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        while counts[0] > 0 {
            let rest = longest.saturating_sub(began.elapsed());
            if rest.is_zero() {
                break;
            }
            counts = self.done.wait_timeout(counts, rest).unwrap_or_else(|e| e.into_inner()).0;
        }
        *counts
    }
}

/// Queues, ahead of any queued, the remake of every host pipeline made with
/// one of `changed`, whose code a live reload of the replacement shaders
/// put in use (`super::Shader::put_in_use`), for reload `reload`
/// ([`Pending::remade_on_reload`]). Each is made on a worker as any other,
/// and its draws and dispatches go on with the one in use until it is made
/// ([`ready`]). With the remakes queued.
pub(crate) fn remake_with(changed: &[Arc<Shader>], reload: u64) -> (u64, Arc<Remakes>) {
    let remakes = Arc::new(Remakes::new());
    if changed.is_empty() {
        return (0, remakes);
    }
    let affected: Vec<Arc<Pending>> = {
        let shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        shared
            .iter()
            .flat_map(HashMap::values)
            .filter(|p| p.remade_on_reload() && made_with(&p.shaders, changed))
            .cloned()
            .collect()
    };
    remakes.counts.lock().unwrap_or_else(|e| e.into_inner())[0] = affected.len() as u64;
    for p in &affected {
        start(&Arc::new(Pending::remake_of(p, reload, &remakes)), REQUESTED);
    }
    (affected.len() as u64, remakes)
}

/// Whether a pipeline of `shaders` is made with one of `changed`.
fn made_with(shaders: &[Arc<Shader>], changed: &[Arc<Shader>]) -> bool {
    shaders.iter().any(|s| changed.iter().any(|c| Arc::ptr_eq(s, c)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shader(stage: &'static str, hash: &str) -> Arc<Shader> {
        Arc::new(Shader {
            stage,
            hash: hash.to_owned(),
            container: Vec::new(),
            translated: OnceLock::new(),
            quad: OnceLock::new(),
            live: Mutex::new(None),
        })
    }

    #[test]
    fn deferred_work_is_promoted_once_and_demand_precedes_loading() {
        let p = || Arc::new(Pending::new(vec![shader("pixel", "aa")], None));
        let (medium, cheap) = (p(), p());
        let mut q = Queue::new();
        q.defer(&medium, super::super::measured::Tier::Loading);
        q.defer(&cheap, super::super::measured::Tier::Background);
        assert!(q.pop().is_none());
        assert_eq!(q.promote_loading(), 1);
        assert_eq!(q.push(&cheap, REQUESTED), Some(true));
        assert!(Arc::ptr_eq(&q.pop().unwrap(), &cheap));
        assert!(Arc::ptr_eq(&q.pop().unwrap(), &medium));
        assert!(q.pop_deferred().is_none());
        assert_eq!(q.promote_loading(), 0);
    }

    #[test]
    fn each_translation_owns_one_shared_binding_plan() {
        let first = translation(false, 0, &[1]);
        let replacement = translation(true, 1, &[2]);
        assert!(Arc::ptr_eq(&first.binding_plan(), &first.binding_plan()));
        assert!(!Arc::ptr_eq(&first.binding_plan(), &replacement.binding_plan()));
    }

    #[test]
    fn matches_measured_shader_groups_and_exact_pipeline_variants() {
        let graphics = Arc::new(Pending::new(vec![shader("mesh", "aa"), shader("pixel", "bb")], None));
        let other = Pending::new(vec![shader("mesh", "cc"), shader("pixel", "bb")], None);
        let compute = Pending::new(vec![shader("compute", "aa")], None);
        let quad = Pending::quad_of(&graphics);
        let empty = HashSet::new();
        let stages = HashSet::from(["[mesh aa, pixel bb]".to_owned()]);
        let keys = HashSet::from([quad.key.clone(), compute.key.clone()]);
        assert!(graphics.matches_measurement(&empty, &stages));
        assert!(!other.matches_measurement(&empty, &stages));
        assert!(quad.matches_measurement(&keys, &empty));
        assert!(!graphics.matches_measurement(&keys, &empty));
        assert!(compute.matches_measurement(&keys, &empty));
    }

    #[test]
    fn preloads_slow_compute_from_play_after_the_recorded_opening() {
        let late = Pending::new(vec![shader("compute", "aa")], None);
        let unrelated = Pending::new(vec![shader("compute", "cc")], None);
        let opening = HashSet::from(["another pipeline".to_owned()]);
        let measured = super::super::measured::Profile {
            keys: HashSet::from([late.key.clone()]),
            stages: HashSet::new(),
            ..Default::default()
        };
        assert!(late.prepare_at_creation(Some(&opening), Some(&measured)));
        assert!(!unrelated.prepare_at_creation(Some(&opening), Some(&measured)));
        let traced = super::super::measured::Profile {
            keys: HashSet::new(), stages: HashSet::from(["[compute aa]".to_owned()]),
            ..Default::default()
        };
        assert!(late.prepare_at_creation(Some(&opening), Some(&traced)));
    }

    #[test]
    fn startup_defers_only_compute_missing_from_a_completed_opening() {
        let compute = Pending::new(vec![shader("compute", "aa")], None);
        let later = Pending::new(vec![shader("compute", "bb")], None);
        let graphics = Pending::new(vec![shader("vertex", "cc")], None);
        let opening = HashSet::from([compute.key.clone()]);
        assert!(later.prepare_at_creation(None, None));
        assert!(graphics.prepare_at_creation(Some(&opening), None));
        assert!(compute.prepare_at_creation(Some(&opening), None));
        assert!(!later.prepare_at_creation(Some(&opening), None));
    }

    #[test]
    fn reload_remakes_the_pipelines_made_with_a_changed_shader() {
        let [vs, ps, other] = [shader("vertex", "aa"), shader("pixel", "bb"), shader("pixel", "cc")];
        // The same program in another container: another shader.
        let twin = shader("pixel", "bb");
        let changed = [ps.clone()];
        assert!(made_with(&[vs.clone(), ps.clone()], &changed));
        assert!(!made_with(&[vs.clone(), other.clone()], &changed));
        assert!(!made_with(&[vs.clone(), twin], &changed));
        assert!(!made_with(&[], &changed));
    }

    #[test]
    fn only_pipelines_made_or_being_made_are_made_again() {
        let ps = shader("pixel", "bb");
        let pending = || Pending::new(vec![ps.clone()], None);
        // Queued or not made: made later from the code in use then.
        let queued = pending();
        queued.queue_state.store(QUEUED, Ordering::Relaxed);
        assert!(!queued.remade_on_reload());
        let warmed = pending();
        warmed.warmed.store(true, Ordering::Relaxed);
        assert!(!warmed.remade_on_reload());
        // Being made: its maker may have read the old code.
        let making = pending();
        making.queue_state.store(MAKING, Ordering::Relaxed);
        assert!(making.remade_on_reload());
        // Made, or refused (the new code may be taken).
        let refused = pending();
        let _ = refused.made.set(None);
        assert!(refused.remade_on_reload());
        // A remake job itself never is.
        let target = Arc::new(pending());
        let _ = target.made.set(None);
        let job = Pending::remake_of(&target, 1, &Arc::new(Remakes::new()));
        let _ = job.made.set(None);
        assert!(!job.remade_on_reload());
    }

    fn translation(replaced: bool, replacement: u64, dxil: &[u8]) -> super::super::Translated {
        super::super::Translated {
            binding_plan: OnceLock::new(),
            host: starrock_shader::emit::HostShader {
                stage: starrock_shader::HwStage::Ps,
                dxil: dxil.to_vec(),
                user_data: Vec::new(),
                samplers: Vec::new(),
                static_samplers: Vec::new(),
                root_cbvs: Vec::new(),
                root_srvs: Vec::new(),
                root_uavs: Vec::new(),
                root_indexed_views: Vec::new(),
                half_views: Vec::new(),
                half_accesses: 0,
                lds_meetings: [0; 2],
                constant_reads: Vec::new(),
                slot_views: Vec::new(),
            },
            used: Vec::new(),
            stores: false,
            stores_by_address: false,
            stores_images: false,
            threads: None,
            replaced,
            replacement,
        }
    }

    #[test]
    fn a_stage_keeps_the_code_it_was_made_with_and_new_ones_take_the_reloaded() {
        use super::super::host::Code;
        let ps = shader("pixel", "bb");
        // At the start: the replacement numbered 7.
        let _ = ps.translated.set(Some(translation(true, 7, b"first")));
        assert_eq!(ps.replacement_in_use(), Some(7));
        let first = ps.code().unwrap();
        assert!(matches!(first, Code::First));
        // Removed: the translation's code again, put in use.
        ps.put_in_use(translation(false, 0, b"translation"));
        assert_eq!(ps.replacement_in_use(), Some(0));
        let now = ps.code().unwrap();
        assert!(!now.of(&ps).unwrap().replaced);
        assert_eq!(now.of(&ps).unwrap().host.dxil, b"translation");
        // A stage made before still reads what it was made with.
        assert_eq!(first.of(&ps).unwrap().host.dxil, b"first");
        // Changed again: the stage made in between keeps its translation alive.
        ps.put_in_use(translation(true, 9, b"second"));
        assert_eq!(now.of(&ps).unwrap().host.dxil, b"translation");
        assert_eq!(ps.code().unwrap().of(&ps).unwrap().host.dxil, b"second");
        assert_eq!(ps.replacement_in_use(), Some(9));
    }

    #[test]
    fn a_shader_not_translated_has_no_code_in_use_to_reload() {
        let ps = shader("pixel", "bb");
        assert_eq!(ps.replacement_in_use(), None);
        let _ = ps.translated.set(None);
        assert_eq!(ps.replacement_in_use(), None);
    }

    #[test]
    fn a_remake_for_an_earlier_reload_does_not_replace_a_later_one() {
        assert!(newer(0, 1));
        assert!(newer(3, 3));
        assert!(newer(3, 4));
        assert!(!newer(4, 3));
    }

    #[test]
    fn a_pipeline_taken_out_of_use_waits_for_frames_and_time() {
        let s = Duration::from_secs;
        assert!(!let_go(10, 12, s(5)));
        assert!(!let_go(10, 30, Duration::from_millis(500)));
        assert!(let_go(10, 18, s(2)));
        // A title whose frames are not counted.
        assert!(!let_go(0, 0, s(10)));
        assert!(let_go(0, 0, s(30)));
    }

    #[test]
    fn remakes_count_down_and_say_what_was_kept() {
        let r = Remakes::new();
        r.counts.lock().unwrap()[0] = 3;
        r.done(true);
        r.done(false);
        assert_eq!(r.wait(Duration::ZERO), [1, 1, 1]);
        r.done(true);
        assert_eq!(r.wait(Duration::from_secs(1)), [0, 2, 1]);
    }
}
