//! Translated shaders kept on disk (decision 0003): under the configured
//! cache folder, keyed by the container's content, by the translator
//! that translated it (the BLAKE3 of its sources and settings, [`builds`]),
//! and by the rules by hash that apply to the container's program
//! (`victory_shader::emit::rules_for`), so a changed translator never serves
//! an old translation, one that did not change keeps its translations
//! through a rebuild, and a rule by hash edited, added or removed translates
//! again only the programs it applies to. Entries go through
//! `victory-pipeline`'s content-addressed cache, which writes them
//! atomically; an entry that does not read back is translated again.
//!
//! The entry is our own encoding of [`HostShader`]: a field added to it
//! must be added to `encode` and `decode` too (entries of older builds
//! are ignored anyway).

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use victory_pipeline::{Cache, CacheKey, Converter};
use victory_shader::emit::{HostShader, StaticSampler, UserData};
use victory_shader::resource::RootIndexedView;
use victory_shader::{HwStage, RootType};

// The codec is also part of the disk identity. Keep its original bytes here so
// old releases' fingerprints can be reconstructed without duplicating the codec.
include!("shader_cache/codec.rs");

static CACHE: OnceLock<Cache> = OnceLock::new();
static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);

/// Keeps translated shaders in `dir` from now on.
pub fn use_shader_cache(dir: PathBuf) {
    match Cache::open(dir) {
        Ok(cache) => {
            let _ = CACHE.set(cache);
        }
        Err(e) => tracing::warn!(error = %e, "shader cache: cannot be opened, every shader is translated afresh"),
    }
}

/// Shaders found in the cache and translated since the start.
pub(crate) fn counts() -> (u64, u64) {
    (HITS.load(Ordering::Relaxed), MISSES.load(Ordering::Relaxed))
}

/// Released ZIPs used LF throughout. Earlier Windows dev builds had CRLF in
/// the lowering source. Rust compiled the same code, but the cache hashed the
/// literal source-file bytes. Reproduce both identities from either checkout.
fn source_prefixes(sources: &[&str], lowering: &str) -> [blake3::Hasher; 2] {
    use std::borrow::Cow;

    let mut release = blake3::Hasher::new();
    let mut windows = blake3::Hasher::new();
    for &source in sources {
        let lf = if source.contains("\r\n") {
            Cow::Owned(source.replace("\r\n", "\n"))
        } else {
            Cow::Borrowed(source)
        };
        let dev = if source == lowering {
            Cow::Owned(lf.replace('\n', "\r\n"))
        } else {
            Cow::Borrowed(lf.as_ref())
        };
        for (hash, text) in [(&mut release, lf.as_ref()), (&mut windows, dev.as_ref())] {
            hash.update(&(text.len() as u64).to_le_bytes());
            hash.update(text.as_bytes());
        }
    }
    [release, windows]
}

/// Keep the original write namespace. Look up earlier releases under their
/// historical names only when the translator, codec and host settings also match.
fn builds() -> &'static [[u8; 32]; 8] {
    static BUILDS: OnceLock<[[u8; 32]; 8]> = OnceLock::new();
    BUILDS.get_or_init(|| {
        let limit = victory_shader::emit::loop_limit();
        if limit != victory_shader::emit::DEFAULT_LOOP_LIMIT {
            tracing::info!(
                limit,
                "VICTORY_SHADER_LOOP_LIMIT: translated loops stop sooner"
            );
        }
        let mut prefixes = source_prefixes(
            victory_shader::sources(), include_str!("../../starrock-shader/src/emit/lower.rs"),
        );
        // Those releases hashed their entire cache module as one source file.
        let prefix = include_bytes!("shader_cache/legacy-key-prefix.txt");
        let codec = include_bytes!("shader_cache/codec.rs");
        for hash in &mut prefixes {
            hash.update(&((prefix.len() + codec.len()) as u64).to_le_bytes());
            hash.update(prefix);
            hash.update(codec);
        }
        let mut options = Vec::new();
        options.extend_from_slice(&limit.to_le_bytes());
        // So are the view heap's null slot (it differs by host GPU) and the
        // null slot that ends the title's slots there (it follows from the
        // host's own regions, `descriptor/host.rs`): a translation cached
        // with another clamp must not be served.
        crate::descriptor::host::probe_view_limit();
        options.extend_from_slice(&victory_shader::emit::view_heap_limit().to_le_bytes());
        options.extend_from_slice(&victory_shader::emit::view_title_limit().to_le_bytes());
        // And whether the host runs waves of 32 (wave64 programs are made
        // for them then): known once the host is made, as it is now.
        options.extend_from_slice(&[u8::from(victory_shader::emit::host_uses_wave32())]);
        // So are the switches a translation reads: without them here a
        // run with a translator switch set is served the translations an
        // earlier run of the same executable cached with the switch unset.
        for name in victory_shader::SWITCHES {
            options.extend_from_slice(name.as_bytes());
            options.extend_from_slice(b"=");
            if let Some(value) = std::env::var_os(name) {
                options.extend_from_slice(value.as_encoded_bytes());
            }
            options.extend_from_slice(&[0]);
        }
        // And which clean-up passes ran over the translated code.
        options.extend_from_slice(&victory_shader::emit::shader_opt().to_le_bytes());
        let [release, dev] = &prefixes;
        [
            (release, b"0.1.2"), (dev, b"0.1.0"), (release, b"0.1.3"), (release, b"0.1.0"),
            (release, b"0.1.1"), (dev, b"0.1.2"), (dev, b"0.1.3"), (dev, b"0.1.1"),
        ].map(|(prefix, namespace)| {
            let mut key = prefix.clone();
            key.update(namespace);
            key.update(&options);
            *key.finalize().as_bytes()
        })
    })
}

/// The translation of a console shader container, from the cache when
/// there is one.
pub(crate) fn host_shader(container: &[u8]) -> Result<HostShader, String> {
    let translate = |c: &[u8]| victory_shader::emit::translate(c).map_err(|e| e.to_string());
    translation(container, "shader.dxil", translate)
}

/// The quad mask variant of a pixel program's translation
/// (`victory_shader::emit::translate_quad_masked`), from the cache when there
/// is one: an entry of its own, beside the program's translation.
pub(crate) fn host_shader_quad_masked(container: &[u8]) -> Result<HostShader, String> {
    let translate = |c: &[u8]| victory_shader::emit::translate_quad_masked(c).map_err(|e| e.to_string());
    translation(container, "shader-quad-mask.dxil", translate)
}

fn translation(
    container: &[u8],
    id: &'static str,
    translate: impl Fn(&[u8]) -> Result<HostShader, String> + Send + Sync,
) -> Result<HostShader, String> {
    match CACHE.get() {
        Some(cache) => cached(
            cache,
            id,
            builds(),
            victory_shader::emit::host_uses_wave32(),
            victory_shader::emit::differs_by_diagnostics(container),
            &victory_shader::emit::rules_for(container),
            container,
            translate,
        ),
        None => translate(container),
    }
}

/// The cache entry's converter: the build, host wave mode, diagnostics mark,
/// rules and container in ([`KEYED`] bytes before the container), the encoded
/// translation out. `ran` tells a miss from a hit.
struct Translate<F> {
    /// The converter's name: the translation or its quad mask variant.
    id: &'static str,
    translate: F,
    ran: AtomicBool,
}

impl<F: Fn(&[u8]) -> Result<HostShader, String> + Send + Sync> Converter for Translate<F> {
    fn id(&self) -> &'static str {
        self.id
    }
    fn version(&self) -> u32 {
        // Version 1 did not distinguish translations made for 32-lane hosts.
        2
    }
    fn convert(&self, input: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.ran.store(true, Ordering::Relaxed);
        let shader = (self.translate)(&input[KEYED..]).map_err(anyhow::Error::msg)?;
        let _zone = victory_tracy::zone!("shader cache: encode");
        Ok(encode(&shader))
    }
}

/// The key's bytes before the container: the build, the host wave mode, the
/// diagnostics mark and the rules.
const KEYED: usize = 32 + 1 + 1 + 32;

/// `diagnostics`: whether this build's translation of the container is one a
/// build without the diagnostics feature does not make
/// (`victory_shader::emit::differs_by_diagnostics`). Only those entries are
/// kept apart: every other translation is the same in both builds, which
/// share them. `rules`: the digest of the rules by hash that apply to the
/// container's program (`victory_shader::emit::rules_for`).
fn cached(
    cache: &Cache,
    id: &'static str,
    builds: &[[u8; 32]],
    wave32: bool,
    diagnostics: bool,
    rules: &[u8; 32],
    container: &[u8],
    translate: impl Fn(&[u8]) -> Result<HostShader, String> + Send + Sync,
) -> Result<HostShader, String> {
    let mut input = [&builds[0][..], &[u8::from(wave32)], &[u8::from(diagnostics)], &rules[..], container].concat();
    debug_assert_eq!(input.len(), KEYED + container.len());
    let converter = Translate {
        id,
        translate,
        ran: AtomicBool::new(false),
    };
    for build in builds {
        input[..32].copy_from_slice(build);
        let path = cache.path_for(&CacheKey::new(&converter, &input));
        if let Ok(bytes) = std::fs::read(&path) && let Some(shader) = decode(&bytes) {
            HITS.fetch_add(1, Ordering::Relaxed);
            tracing::trace!(path = %path.display(), "shader cache: from the cache");
            return Ok(shader);
        }
    }
    input[..32].copy_from_slice(&builds[0]);
    for _ in 0..2 {
        let path = cache
            .get_or_convert(&converter, &input)
            .map_err(|e| format!("{e:#}"))?;
        let read = {
            let _zone = victory_tracy::zone!("shader cache: read");
            std::fs::read(&path).ok().and_then(|b| decode(&b))
        };
        if let Some(shader) = read {
            let (counter, what) = if converter.ran.load(Ordering::Relaxed) {
                (&MISSES, "translated and cached")
            } else {
                (&HITS, "from the cache")
            };
            counter.fetch_add(1, Ordering::Relaxed);
            tracing::trace!(path = %path.display(), "shader cache: {what}");
            return Ok(shader);
        }
        tracing::debug!(path = %path.display(), "shader cache: entry unreadable, translated again");
        let _ = std::fs::remove_file(&path);
    }
    MISSES.fetch_add(1, Ordering::Relaxed);
    (converter.translate)(container)
}

#[cfg(test)]
mod tests {
    use super::*;
    use victory_pipeline::CacheKey;

    #[test]
    fn release_and_windows_checkouts_find_the_same_historical_prefixes() {
        let unix = ["first\n", "lower\nbody\n"];
        let windows = ["first\r\n", "lower\r\nbody\r\n"];
        let release = source_prefixes(&unix, unix[1]);
        let dev = source_prefixes(&windows, windows[1]);
        let historical = |lower: &str| {
            let mut h = blake3::Hasher::new();
            for source in [unix[0], lower] {
                h.update(&(source.len() as u64).to_le_bytes());
                h.update(source.as_bytes());
            }
            h.finalize()
        };
        assert_eq!(release[0].finalize(), historical(unix[1]));
        assert_eq!(release[1].finalize(), historical(windows[1]));
        assert_eq!(release.map(|h| h.finalize()), dev.map(|h| h.finalize()));
    }

    #[test]
    fn reuses_compatible_released_shader_keys_and_rejects_different_rules() {
        let root = std::env::temp_dir().join(format!("starrock-cache-release-{}", std::process::id()));
        let cache = Cache::open(&root).unwrap();
        let container = b"release migration test";
        let builds = [[2; 32], [0; 32], [3; 32], [1; 32]];
        let converter = Translate { id: "shader.dxil", ran: AtomicBool::new(false),
            translate: |_: &[u8]| -> Result<HostShader, String> { panic!("unexpected translation") } };
        // One valid empty VSH1 record.
        let record = [b"VSH1".as_slice(), &[0u8; 60]].concat();
        assert!(decode(&record).is_some());
        for build in &builds {
            let input = [&build[..], &[1, 0], &[8u8; 32], &container[..]].concat();
            let path = cache.path_for(&CacheKey::new(&converter, &input));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &record).unwrap();
            assert!(cached(&cache, "shader.dxil", &builds, true, false, &[8; 32], container,
                |_| panic!("a compatible release should hit")).is_ok());
            assert!(cached(&cache, "shader.dxil", &builds, true, false, &[9; 32], container,
                |_| Err("rules changed".into())).is_err());
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
