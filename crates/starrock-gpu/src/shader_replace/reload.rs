//! Live reload: the folder read again while the title runs, and the code
//! that changed put to use in the running title, so that a replacement can
//! be changed and its picture and frame rate seen without a restart.
//!
//! - When: at F5 in the game window ([`reload_soon`], `starrock-hle`'s
//!   `gameinput`), and with `STARROCK_SHADER_RELOAD=1` when the folder's
//!   files change: a thread of its own looks at their sizes and times once a
//!   second ([`snapshot`]) and reads the folder again when one changed; what
//!   changed is told by the files' contents ([`plan`]). The reading, the
//!   checks and the translations are all on that thread.
//! - The folder is read as at the start, and a file is checked the same way;
//!   a refused one leaves what was in use for its program, with its line
//!   ("shader replacement refused: <why>; what was in use for the program
//!   stays"). Each program whose container changed ([`Change`]: code changed,
//!   a new replacement, a removed one) is then tried on the programs in use:
//!   their translation made again with the files just read (`TRYING`), whose
//!   check of the bindings is that of a program's first use. A program
//!   refused there keeps what it had too.
//! - A `.views` or `.interface` file that changes (or comes or goes with its
//!   container) changes the program's interface, which the host keeps in
//!   places beside the pipelines (the programs that pick structures from the
//!   view heap, `crate::rt`'s views): that program stays as it was, with a line
//!   saying the change needs a restart.
//! - The changes taken are put in use at once (`super::FILES`, and each
//!   program's translation, `crate::pipeline::Shader::put_in_use`), and
//!   every host pipeline made with one of the programs is made again on the
//!   pipeline workers, ahead of any queued (`crate::pipeline::remake_with`).
//!   Its draws and dispatches go on with the pipeline they had until the new
//!   one is made; the one taken out of use is let go once frames and seconds
//!   have passed and the submissions running then have finished (`make`'s
//!   grave). A pipeline not made yet is made from the code in use when it is.
//! - A program translated for its first use while a reload puts files in use
//!   may have taken the files before: the reloading thread looks again one
//!   and five seconds after, and makes again what took a file the folder no
//!   longer has ([`reconcile`]).
//! - The caches: the translations' cache holds translations, never a
//!   replacement (`super`); the pipelines' blobs on disk are named by a
//!   hash of their code (`crate::pipeline::blobs::name`), so new code is a new
//!   name; the title pipelines (`make`'s `SHARED`) and the list of the title's
//!   creations are by the title's containers, which a reload does not
//!   change, and each keeps its host pipeline beside it.
//!
//! Lines: one "shader reload: program changed" per program whose change is
//! put in use, and one "shader reload: done" per reload with the counts; on
//! the frame-rate counter's card (F3), "SHADERS RELOADED: n" for two
//! seconds ([`shown_note`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use super::{FILES, FOLDER, File, Files, Interface, Key, Read, TRYING, View, files, read};
use crate::pipeline::{Shader, Translated};

/// What a reload does with a program's container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    /// Its code changed.
    Code,
    /// A replacement for a program that had none.
    New,
    /// Its replacement taken out: the translation's code again.
    Removed,
}

impl Change {
    fn says(self) -> &'static str {
        match self {
            Change::Code => "code changed",
            Change::New => "a new replacement",
            Change::Removed => "replacement removed, the translation's code again",
        }
    }
}

/// A reload's plan, from the files in use and a reading of the folder.
#[derive(Default)]
struct Plan {
    /// The files to put in use if every change is taken.
    next: Files,
    /// The programs whose container changed, in the order of their names.
    changes: Vec<(Key, Change)>,
    /// The programs whose interface changed, and how: they stay as they were.
    restart: Vec<(Key, String)>,
    /// The programs the reading refused a file of: they stay as they were.
    refused: Vec<Key>,
}

/// The plan for reading `read` with `old` in use: a program whose file was
/// refused, or whose interface changed, keeps its file in use (or none); one
/// whose container's bytes are the same keeps the file in use (and its
/// translations, which name it, [`File::id`]); the others change.
fn plan(old: &Files, read: Read) -> Plan {
    let Read { files: new, refused } = read;
    let mut keys: Vec<&Key> = old.keys().chain(new.keys()).chain(refused.iter()).collect();
    keys.sort();
    keys.dedup();
    let mut plan = Plan::default();
    for key in keys {
        let (was, is) = (old.get(key), new.get(key));
        let keep = |next: &mut Files| {
            if let Some(was) = was {
                next.insert(key.clone(), was.clone());
            }
        };
        if refused.contains(key) {
            keep(&mut plan.next);
            plan.refused.push(key.clone());
            continue;
        }
        if let Some(why) = interface_change(was.map(|f| &**f), is.map(|f| &**f)) {
            keep(&mut plan.next);
            plan.restart.push((key.clone(), why));
            continue;
        }
        let change = match (was, is) {
            (Some(was), Some(is)) if was.bytes == is.bytes => {
                keep(&mut plan.next);
                continue;
            }
            (Some(_), Some(_)) => Change::Code,
            (None, Some(_)) => Change::New,
            (Some(_), None) => Change::Removed,
            (None, None) => continue,
        };
        if let Some(is) = is {
            plan.next.insert(key.clone(), is.clone());
        }
        plan.changes.push((key.clone(), change));
    }
    plan
}

/// How the interface a program's file declares changed from `was` to `is`
/// (none: no file), if it did: its `.views` declaration (the views and the
/// `heap` line) or its `.interface` file.
fn interface_change(was: Option<&File>, is: Option<&File>) -> Option<String> {
    fn views(f: Option<&File>) -> (&[View], bool) {
        f.map_or((&[][..], false), |f| (&f.views[..], f.heap))
    }
    fn interface(f: Option<&File>) -> Option<&Interface> {
        f.and_then(|f| f.interface.as_ref())
    }
    let mut what = Vec::new();
    if views(was) != views(is) {
        what.push(".views declaration");
    }
    if interface(was) != interface(is) {
        what.push(".interface file");
    }
    if what.is_empty() {
        return None;
    }
    let what = what.join(" and ");
    Some(match (was, is) {
        (None, _) => format!("a new replacement with a {what}"),
        (_, None) => format!("a replacement removed with its {what}"),
        _ => format!("its {what} changed"),
    })
}

/// Whether a change is taken for the programs in use, by their translations
/// made again with it (`replaced`: whether each put a replacement in place;
/// `None` for one that does not translate): each must have the replacement
/// (or, for a removal, the translation's code). Why not, if not.
fn takes(change: Change, replaced: &[Option<bool>]) -> Result<(), String> {
    let wanted = change != Change::Removed;
    for &r in replaced {
        match r {
            None if wanted => {
                return Err("the program does not translate, and its replacement was refused or has no .interface \
                            file"
                    .to_owned());
            }
            None => return Err("the program does not translate without its replacement".to_owned()),
            Some(r) if r != wanted => {
                return Err("its bindings were refused (the line above says why)".to_owned());
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// Puts back in `next` the file `old` has in use for `key` (or none).
fn keep_old(next: &mut Files, old: &Files, key: &Key) {
    match old.get(key) {
        Some(was) => next.insert(key.clone(), was.clone()),
        None => next.remove(key),
    };
}

/// Runs `f` with `files` as the folder's on this thread (`TRYING`).
fn with_trying<T>(files: &Arc<Files>, f: impl FnOnce() -> T) -> T {
    struct Back;
    impl Drop for Back {
        fn drop(&mut self) {
            TRYING.with_borrow_mut(|t| *t = None);
        }
    }
    TRYING.with_borrow_mut(|t| *t = Some(files.clone()));
    let _back = Back;
    f()
}

/// Reloads so far, each a number of its own (the remakes made for a reload
/// before another's are not put in their place, `crate::pipeline::remake_with`).
static RELOADS: AtomicU64 = AtomicU64::new(0);

/// How long a reload waits for its remakes before it says it is done.
const REMAKE_WAIT: Duration = Duration::from_secs(60);

/// Reads the folder again and puts what changed in use; `trigger` says why.
/// Whether something was put in use.
fn reload(trigger: &str, asked: bool) -> bool {
    let Some(Ok(dir)) = FOLDER.get() else {
        return false;
    };
    let began = Instant::now();
    let number = RELOADS.fetch_add(1, Relaxed) + 1;
    let old = files();
    let read = match read(dir, true) {
        Ok(read) => read,
        Err(why) => {
            tracing::warn!("shader reload: {why}; the replacements in use stay");
            return false;
        }
    };
    let mut plan = plan(&old, read);
    for (key, why) in &plan.restart {
        tracing::warn!(
            hash = %key.0,
            stage = key.1,
            "shader reload: this change needs a restart ({why}); the program stays as it was until then"
        );
    }
    // Each change tried on the programs in use with the files read, before
    // any is put in use.
    let trying = Arc::new(plan.next.clone());
    let mut refused = plan.refused.len();
    let (mut changed, mut programs) = (0usize, 0usize);
    let mut swaps: Vec<(Arc<Shader>, Translated)> = Vec::new();
    for (key, change) in &plan.changes {
        let shaders = crate::pipeline::translated_shaders(|s| s.stage == key.1 && s.hash == key.0);
        let again: Vec<Option<Translated>> =
            with_trying(&trying, || shaders.iter().map(|s| s.translate_again()).collect());
        let replaced: Vec<Option<bool>> = again.iter().map(|t| t.as_ref().map(|t| t.replaced)).collect();
        let file = trying.get(key).or_else(|| old.get(key)).map(|f| f.path.display().to_string()).unwrap_or_default();
        if let Err(why) = takes(*change, &replaced) {
            refused += 1;
            keep_old(&mut plan.next, &old, key);
            tracing::warn!(
                hash = %key.0,
                stage = key.1,
                file = %file,
                "shader reload: refused for the program in use: {why}; what was in use for it stays"
            );
            continue;
        }
        changed += 1;
        programs += shaders.len();
        tracing::info!(
            hash = %key.0,
            stage = key.1,
            change = change.says(),
            file = %file,
            in_use = shaders.len(),
            "shader reload: program changed"
        );
        swaps.extend(shaders.into_iter().zip(again.into_iter().flatten()));
    }
    // Put in use: the files first, so that a program translated from now on
    // takes them, then the translations, then the pipelines made again.
    *FILES.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(plan.next));
    let shaders: Vec<Arc<Shader>> = swaps.iter().map(|(s, _)| s.clone()).collect();
    for (shader, t) in swaps {
        shader.put_in_use(t);
    }
    let (queued, remakes) = crate::pipeline::remake_with(&shaders, number);
    let [left, made, not_made] = remakes.wait(REMAKE_WAIT);
    let restart = plan.restart.len();
    if !asked && changed + refused + restart == 0 {
        tracing::debug!("shader reload: the folder's files were touched, none differs from what is in use");
        return false;
    }
    tracing::info!(
        trigger,
        files_changed = changed,
        refused,
        needs_restart = restart,
        programs,
        pipelines_remade = made,
        pipelines_not_made = not_made,
        pipelines_still_being_made = left,
        pipelines_queued = queued,
        ms = began.elapsed().as_millis() as u64,
        "shader reload: done"
    );
    let mut note = format!("SHADERS RELOADED: {changed}");
    if refused > 0 {
        note.push_str(&format!(", REFUSED: {refused}"));
    }
    if restart > 0 {
        note.push_str(&format!(", RESTART: {restart}"));
    }
    *NOTE.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), note));
    changed > 0
}

/// Makes again the translations in use that took or refused a file the
/// folder no longer has (a program first translated while a reload put files
/// in use), and their host pipelines.
fn reconcile() {
    let current = files();
    // (a program that does not translate has none in use, and is left)
    let stale = crate::pipeline::translated_shaders(|s| {
        let want = current.get(&(s.hash.clone(), s.stage)).map_or(0, |f| f.id);
        s.replacement_in_use().is_some_and(|id| id != want)
    });
    if stale.is_empty() {
        return;
    }
    let mut again = Vec::new();
    for s in stale {
        let want = current.contains_key(&(s.hash.clone(), s.stage));
        if let Some(t) = s.translate_again().filter(|t| t.replaced == want) {
            s.put_in_use(t);
            again.push(s);
        }
    }
    let (queued, _) = crate::pipeline::remake_with(&again, RELOADS.fetch_add(1, Relaxed) + 1);
    tracing::info!(
        programs = again.len(),
        pipelines_queued = queued,
        "shader reload: programs first translated during a reload with the files before it, made again"
    );
}

/// What the counter's card says of the last reload, and since when.
static NOTE: Mutex<Option<(Instant, String)>> = Mutex::new(None);

/// How long the card says it.
const NOTE_FOR: Duration = Duration::from_secs(2);

/// What the frame-rate counter's card says of the last reload, for two
/// seconds after it (`crate::ui::counter`).
pub(crate) fn shown_note() -> Option<String> {
    let note = NOTE.lock().unwrap_or_else(|e| e.into_inner());
    note.as_ref().filter(|(at, _)| at.elapsed() < NOTE_FOR).map(|(_, said)| said.clone())
}

/// Whether the folder is watched (`STARROCK_SHADER_RELOAD=1`).
fn watching() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STARROCK_SHADER_RELOAD").is_ok_and(|v| v.trim() == "1"))
}

/// Whether a reload was asked for (F5) and not begun yet.
static ASKED: Mutex<bool> = Mutex::new(false);
static WAKE: Condvar = Condvar::new();

/// F5: reads the folder again and puts what changed in use, on the
/// reloading thread (the caller does not wait). Nothing before the folder
/// was opened (`super::open`).
pub fn reload_soon() {
    if !matches!(FOLDER.get(), Some(Ok(_))) {
        return;
    }
    *ASKED.lock().unwrap_or_else(|e| e.into_inner()) = true;
    WAKE.notify_all();
    start();
}

/// Starts the reloading thread now if the folder is watched (`super::open`).
pub(super) fn watch_if_asked() {
    if watching() {
        start();
    }
}

/// Starts the reloading thread, once.
fn start() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new().name("starrock-shader-reload".into()).spawn(run);
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "shader reload: no thread to reload on, the replacements stay as read");
        }
    });
}

/// The reloading thread: reloads when asked and, watching, when the folder's
/// files change; looks again for programs translated meanwhile ([`reconcile`]);
/// lets go of the pipelines taken out of use (`crate::pipeline::sweep_reloaded`).
fn run() {
    let Some(Ok(dir)) = FOLDER.get() else {
        return;
    };
    let watch = watching();
    if watch {
        tracing::info!(
            folder = %dir.display(),
            "shader reload: the folder is watched (STARROCK_SHADER_RELOAD=1), a change is put in use within about a \
             second; F5 reloads at once"
        );
    }
    let mut seen = snapshot(dir);
    let mut looks: Vec<Instant> = Vec::new();
    let mut graves = 0;
    loop {
        let asked = {
            let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
            if !*asked {
                asked = if watch || graves > 0 || !looks.is_empty() {
                    WAKE.wait_timeout(asked, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner()).0
                } else {
                    WAKE.wait(asked).unwrap_or_else(|e| e.into_inner())
                };
            }
            std::mem::take(&mut *asked)
        };
        let now = (asked || watch).then(|| snapshot(dir));
        let reloaded = if asked {
            reload("F5", true)
        } else if watch && now.as_ref().is_some_and(|now| *now != seen) {
            reload("the folder's files changed", false)
        } else {
            false
        };
        if let Some(now) = now {
            seen = now;
        }
        if reloaded {
            let at = Instant::now();
            looks.extend([at + Duration::from_secs(1), at + Duration::from_secs(5)]);
        }
        let due = looks.len();
        looks.retain(|at| Instant::now() < *at);
        if looks.len() < due {
            reconcile();
        }
        graves = crate::pipeline::sweep_reloaded();
    }
}

/// The folder's files a reload reads, by name: size and time last written.
type Snapshot = BTreeMap<String, (u64, Option<SystemTime>)>;

/// [`Snapshot`] of `dir` now (empty if it cannot be read).
fn snapshot(dir: &Path) -> Snapshot {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let name = e.file_name().into_string().ok()?;
        let meta = e.metadata().ok()?;
        meta.is_file().then(|| (name, meta.len(), meta.modified().ok()))
    });
    snapshot_of(entries)
}

/// [`Snapshot`] of a folder's entries (name, size, time).
fn snapshot_of(entries: impl IntoIterator<Item = (String, u64, Option<SystemTime>)>) -> Snapshot {
    entries.into_iter().filter(|(name, ..)| watched(name)).map(|(name, len, at)| (name, (len, at))).collect()
}

/// Whether a file of the folder is one a reload reads: a container, a
/// declaration or an interface (not one being written, `super::being_written`).
fn watched(name: &str) -> bool {
    let path = PathBuf::from(name);
    !super::being_written(&path) && path.extension().is_some_and(|e| e == "dxil" || e == "views" || e == "interface")
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn key(hash: &str, stage: &'static str) -> Key {
        (hash.to_owned(), stage)
    }

    fn file(bytes: &[u8], views: Vec<View>, interface: Option<Interface>) -> Arc<File> {
        Arc::new(File {
            id: super::super::NEXT_ID.fetch_add(1, Relaxed),
            path: PathBuf::from("x"),
            bytes: bytes.to_vec(),
            digest_set: false,
            bindings: Vec::new(),
            views,
            heap: false,
            interface,
        })
    }

    fn read(files: &[(Key, Arc<File>)], refused: &[Key]) -> Read {
        Read {
            files: files.iter().cloned().collect(),
            refused: refused.iter().cloned().collect::<HashSet<_>>(),
        }
    }

    const VIEW: View = View { k: 0, slot: 1, dword: 24, positions: false };

    #[test]
    fn the_same_bytes_change_nothing_and_keep_the_file_in_use() {
        let a = key("00000000000000aa", "compute");
        let was = file(b"one", Vec::new(), None);
        let old: Files = [(a.clone(), was.clone())].into_iter().collect();
        let plan = plan(&old, read(&[(a.clone(), file(b"one", Vec::new(), None))], &[]));
        assert!(plan.changes.is_empty() && plan.restart.is_empty() && plan.refused.is_empty());
        // The file in use, by its number: its translations stay current.
        assert_eq!(plan.next[&a].id, was.id);
    }

    #[test]
    fn changed_new_and_removed_containers_are_changes() {
        let [a, b, c] = [key("00000000000000aa", "compute"), key("00000000000000bb", "pixel"), key("00000000000000cc", "vertex")];
        let old: Files = [(a.clone(), file(b"one", Vec::new(), None)), (c.clone(), file(b"three", Vec::new(), None))]
            .into_iter()
            .collect();
        let is_a = file(b"one, changed", Vec::new(), None);
        let is_b = file(b"two", Vec::new(), None);
        let plan = plan(&old, read(&[(a.clone(), is_a.clone()), (b.clone(), is_b.clone())], &[]));
        assert_eq!(plan.changes, vec![(a.clone(), Change::Code), (b.clone(), Change::New), (c.clone(), Change::Removed)]);
        assert_eq!(plan.next[&a].id, is_a.id);
        assert_eq!(plan.next[&b].id, is_b.id);
        // Removed: the program goes back to its translation.
        assert!(!plan.next.contains_key(&c));
    }

    #[test]
    fn a_refused_file_leaves_what_was_in_use() {
        let [a, b] = [key("00000000000000aa", "compute"), key("00000000000000bb", "pixel")];
        let was = file(b"one", Vec::new(), None);
        let old: Files = [(a.clone(), was.clone())].into_iter().collect();
        // The container of `a` no longer parses (not in the reading's files);
        // `b`'s new one is refused, and it had none.
        let plan = plan(&old, read(&[], &[a.clone(), b.clone()]));
        assert!(plan.changes.is_empty());
        assert_eq!(plan.refused, vec![a.clone(), b.clone()]);
        assert_eq!(plan.next[&a].id, was.id);
        assert!(!plan.next.contains_key(&b));
    }

    #[test]
    fn an_interface_change_needs_a_restart_and_leaves_the_program() {
        let [a, b, c, d] = [
            key("00000000000000aa", "compute"),
            key("00000000000000bb", "compute"),
            key("00000000000000cc", "compute"),
            key("00000000000000dd", "compute"),
        ];
        let was_a = file(b"one", vec![VIEW], None);
        let was_c = file(b"three", Vec::new(), Some(Interface::default()));
        let old: Files = [(a.clone(), was_a.clone()), (c.clone(), was_c.clone())].into_iter().collect();
        let strides = Interface { strides: true, ..Interface::default() };
        let plan = plan(
            &old,
            read(
                &[
                    // a: its views changed, and its code.
                    (a.clone(), file(b"one, changed", vec![View { dword: 32, ..VIEW }], None)),
                    // b: new, with a declaration.
                    (b.clone(), file(b"two", vec![VIEW], None)),
                    // c: its interface changed.
                    (c.clone(), file(b"three", Vec::new(), Some(strides))),
                ],
                &[],
            ),
        );
        let restart: Vec<&Key> = plan.restart.iter().map(|(k, _)| k).collect();
        assert_eq!(restart, vec![&a, &b, &c]);
        assert!(plan.changes.is_empty());
        assert_eq!(plan.next[&a].id, was_a.id);
        assert!(!plan.next.contains_key(&b));
        assert_eq!(plan.next[&c].id, was_c.id);
        assert!(plan.restart[0].1.contains(".views"));
        assert!(plan.restart[1].1.starts_with("a new replacement"));
        assert!(plan.restart[2].1.contains(".interface"));
        // d: a removal of one with a declaration.
        let old: Files = [(d.clone(), file(b"four", vec![VIEW], None))].into_iter().collect();
        let plan = super::plan(&old, read(&[], &[]));
        assert!(plan.changes.is_empty() && plan.next.contains_key(&d));
        assert!(plan.restart[0].1.starts_with("a replacement removed"));
    }

    #[test]
    fn a_code_change_keeps_an_unchanged_declaration() {
        let a = key("00000000000000aa", "compute");
        let old: Files = [(a.clone(), file(b"one", vec![VIEW], Some(Interface::default())))].into_iter().collect();
        let plan = plan(&old, read(&[(a.clone(), file(b"two", vec![VIEW], Some(Interface::default())))], &[]));
        assert_eq!(plan.changes, vec![(a, Change::Code)]);
    }

    #[test]
    fn a_change_is_taken_only_if_every_program_in_use_takes_it() {
        assert!(takes(Change::Code, &[]).is_ok());
        assert!(takes(Change::Code, &[Some(true), Some(true)]).is_ok());
        assert!(takes(Change::New, &[Some(true), Some(false)]).is_err());
        assert!(takes(Change::New, &[None]).is_err());
        // A removal takes the translation's code.
        assert!(takes(Change::Removed, &[Some(false)]).is_ok());
        assert!(takes(Change::Removed, &[Some(true)]).is_err());
        assert!(takes(Change::Removed, &[None]).is_err());
    }

    #[test]
    fn a_refusal_puts_back_what_was_in_use() {
        let [a, b] = [key("00000000000000aa", "compute"), key("00000000000000bb", "pixel")];
        let was = file(b"one", Vec::new(), None);
        let old: Files = [(a.clone(), was.clone())].into_iter().collect();
        let mut next: Files =
            [(a.clone(), file(b"one, changed", Vec::new(), None)), (b.clone(), file(b"two", Vec::new(), None))]
                .into_iter()
                .collect();
        keep_old(&mut next, &old, &a);
        keep_old(&mut next, &old, &b);
        assert_eq!(next[&a].id, was.id);
        assert!(!next.contains_key(&b));
    }

    #[test]
    fn the_watch_sees_sizes_and_times_of_the_files_read() {
        let t = |s: u64| Some(SystemTime::UNIX_EPOCH + Duration::from_secs(s));
        let entries = |len: u64, at: u64| {
            vec![
                ("00000000000000aa.compute.dxil".to_owned(), len, t(at)),
                ("00000000000000aa.compute.views".to_owned(), 10, t(1)),
                ("00000000000000aa.compute.interface".to_owned(), 10, t(1)),
                // Being written, and others: not looked at.
                ("00000000000000bb.compute.dxil.part".to_owned(), len, t(at)),
                ("notes.txt".to_owned(), len, t(at)),
            ]
        };
        let first = snapshot_of(entries(100, 5));
        assert_eq!(first.len(), 3);
        assert_eq!(first, snapshot_of(entries(100, 5)));
        assert_ne!(first, snapshot_of(entries(101, 5)));
        assert_ne!(first, snapshot_of(entries(100, 6)));
        let mut fewer = entries(100, 5);
        fewer.remove(1);
        assert_ne!(first, snapshot_of(fewer));
    }

    #[test]
    fn trying_files_are_this_threads_until_the_try_ends() {
        let a = key("00000000000000aa", "compute");
        let tried: Arc<Files> = Arc::new([(a.clone(), file(b"one", Vec::new(), None))].into_iter().collect());
        let seen = with_trying(&tried, || (super::super::trying(), files().contains_key(&a)));
        assert_eq!(seen, (true, true));
        assert!(!super::super::trying());
    }
}
