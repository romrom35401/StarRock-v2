//! Lifetime and memory measurements for the opt-in pipeline capture.
use crate::hostmem::{POOLS, Place};
use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Graphics::Direct3D12::ID3D12PipelineState;

#[derive(Default)]
struct Counts {
    made: AtomicU64,
    freed: AtomicU64,
    live_bytes: AtomicU64,
}

pub(crate) struct Allocation<'a> {
    counts: &'a Counts,
    bytes: u64,
}

impl Counts {
    fn allocate(&self, bytes: u64) -> Allocation<'_> {
        self.made.fetch_add(1, Relaxed);
        self.live_bytes.fetch_add(bytes, Relaxed);
        Allocation {
            counts: self,
            bytes,
        }
    }
}

impl Drop for Allocation<'_> {
    fn drop(&mut self) {
        self.counts.live_bytes.fetch_sub(self.bytes, Relaxed);
        self.counts.freed.fetch_add(1, Relaxed);
    }
}

#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Route {
    Compute,
    Graphics,
    Mesh,
    EnginePso,
    CommittedBuffer,
    PlacedBuffer,
    CommittedTexture,
    PlacedTexture,
    Heap,
}
const ROUTES: [&str; 9] = [
    "pso_compute",
    "pso_graphics",
    "pso_mesh",
    "pso_engine",
    "committed_buffer",
    "placed_buffer",
    "committed_texture",
    "placed_texture",
    "tagged_heap",
];
static COUNTS: [Counts; ROUTES.len()] = [const {
    Counts {
        made: AtomicU64::new(0),
        freed: AtomicU64::new(0),
        live_bytes: AtomicU64::new(0),
    }
}; ROUTES.len()];

impl Route {
    pub(crate) fn allocate(self, bytes: u64) -> Allocation<'static> {
        COUNTS[self as usize].allocate(bytes)
    }

    pub(crate) fn track(self, bytes: u64) -> Option<Allocation<'static>> {
        super::usage::enabled().then(|| self.allocate(bytes))
    }
}

#[cfg(test)]
pub(crate) fn route_snapshot(route: Route) -> [u64; 3] {
    let c = &COUNTS[route as usize];
    [
        c.made.load(Relaxed),
        c.freed.load(Relaxed),
        c.live_bytes.load(Relaxed),
    ]
}

/// Shared native shadow variants bypass creation. Internal helper PSOs have no cached-size measurement.
pub(crate) fn engine_pso(pso: &ID3D12PipelineState) {
    crate::hostmem::profile_native(pso, Route::EnginePso, 0);
}

pub(super) fn save(file: &Path, frame: u64) -> io::Result<()> {
    static WRITER: Mutex<()> = Mutex::new(());
    let _writer = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    let file = OpenOptions::new().create(true).append(true).open(file)?;
    let first = file.metadata()?.len() == 0;
    let mut out = BufWriter::new(file);
    use crate::heaps::Kind;
    let buffers = crate::heaps::pool_usage();
    let textures = crate::texheap::pool_usage();
    let (rt_positions, rt_structures) = crate::rt::pool_usage();
    let game_wc = crate::hostmem::title_wc_heap_use()
        .filter(|[used, size, _]| *size > 0 && used <= size)
        .map(|[used, size, _]| [size, used]);
    let layouts = [
        ("gpu_buffer_pool", Some(buffers[Kind::Card as usize])),
        ("upload_buffer_pool", Some(buffers[Kind::Upload as usize])),
        ("readback_buffer_pool", Some(buffers[Kind::ReadBack as usize])),
        ("shared_buffer_pool", Some(buffers[Kind::Shared as usize])),
        ("texture_pool", textures.map(|v| v[0])),
        ("render_target_pool", textures.map(|v| v[1])),
        ("small_texture_pool", textures.map(|v| v[2])),
        ("rt_position_address_pool", rt_positions),
        ("rt_structure_pool", Some(rt_structures)),
    ];
    let other_pools = [
        ("game_wc_pool", game_wc),
        ("list_scratch_pool", Some(crate::host::scratch_pool_usage())),
    ];
    let pools = layouts.iter().map(|&(name, stats)| (name, stats.map(|s| s.bytes()))).chain(other_pools);
    if first {
        write!(
            out,
            "unix_ms\tframe\tfirst_world_frame\tprivate_commit_bytes\tworking_set_bytes\tgpu_dedicated_bytes\tgpu_shared_bytes\tuntagged_objects\ttracked_pc_bytes\ttracked_card_bytes\tpc_heap_slack_bytes\tcard_heap_slack_bytes"
        )?;
        for (pool, _) in pools.clone() {
            write!(out, "\t{pool}_reserved_bytes\t{pool}_active_bytes\t{pool}_free_bytes")?;
        }
        for (pool, _) in layouts {
            for field in ["blocks", "free_ranges", "smallest_free_bytes", "largest_free_bytes", "fragmented_min_bytes"] {
                write!(out, "\t{pool}_{field}")?;
            }
        }
        write!(out, "\tbuffer_idle_blocks_released\tavailable_system_ram_bytes\tram_spare_timeout_ms\tbuffer_heap_recreations\tpso_budget_mib\tpso_retained_blob_bytes\tpso_retained_entries\tpso_evictions\tpso_rebuilds")?;
        for pool in POOLS {
            let name = pool.name().replace([' ', ','], "_");
            write!(out, "\t{name}_pc_bytes\t{name}_card_bytes")?;
        }
        for (i, name) in ROUTES.iter().enumerate() {
            write!(out, "\t{name}_allocs\t{name}_frees\t{name}_live")?;
            if i < Route::EnginePso as usize {
                write!(out, "\t{name}_live_cached_blob_bytes")?;
            } else if i > Route::EnginePso as usize {
                write!(out, "\t{name}_live_allocation_bytes")?;
            }
        }
        writeln!(out)?;
    }
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    memory.cb = size_of_val(&memory) as u32;
    // SAFETY: the caller owns the output structure and queries its own process.
    let ok = unsafe {
        K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut memory).cast(), memory.cb)
    } != 0;
    let gpu = crate::host::host().and_then(|h| h.video_memory_groups());
    let cell = |v: Option<u64>| v.map(|v| v.to_string()).unwrap_or_default();
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let a = crate::hostmem::now();
    write!(
        out,
        "{ms}\t{frame}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        cell(crate::capture::first_world_frame()),
        cell(ok.then_some(memory.PrivateUsage as u64)),
        cell(ok.then_some(memory.WorkingSetSize as u64)),
        cell(gpu.map(|v| v[0][1])),
        cell(gpu.map(|v| v[1][1])),
        crate::hostmem::untagged(),
        a.total(Place::Pc),
        a.total(Place::Card),
        a.free[Place::Pc as usize],
        a.free[Place::Card as usize]
    )?;
    for (_, usage) in pools {
        match usage {
            Some([reserved, active]) => write!(out, "\t{reserved}\t{active}\t{}", reserved - active)?,
            None => write!(out, "\t\t\t")?,
        }
    }
    for (_, layout) in layouts {
        if let Some(s) = layout {
            write!(out, "\t{}\t{}\t{}\t{}\t{}", s.blocks, s.free_ranges, s.smallest_free, s.largest_free, s.fragmented_min)?;
        } else {
            write!(out, "\t\t\t\t\t")?;
        }
    }
    let available = crate::host::available_physical_ram();
    write!(out, "\t{}\t{}\t{}", crate::heaps::idle_releases(), cell(available), crate::heaps::ram_spare_ms(available))?;
    write!(out, "\t{}", crate::heaps::recreated())?;
    for value in super::adaptive::stats() { write!(out, "\t{value}")?; }
    for pool in POOLS {
        let bytes = a.pools[pool as usize];
        write!(
            out,
            "\t{}\t{}",
            bytes[Place::Pc as usize],
            bytes[Place::Card as usize]
        )?;
    }
    for (i, c) in COUNTS.iter().enumerate() {
        let freed = c.freed.load(Relaxed);
        let made = c.made.load(Relaxed);
        write!(out, "\t{made}\t{freed}\t{}", made.saturating_sub(freed))?;
        if i != Route::EnginePso as usize {
            write!(out, "\t{}", c.live_bytes.load(Relaxed))?;
        }
    }
    writeln!(out)?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_report_keeps_sampling_when_object_counts_are_steady() {
        let path = std::env::temp_dir().join(format!(
            "starrock-memory-test-{}-{}.tsv",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        save(&path, 100).unwrap();
        save(&path, 120).unwrap();
        let data = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let mut lines = data.lines();
        let columns: Vec<_> = lines.next().unwrap().split('\t').collect();
        for field in [
            "pso_graphics_frees",
            "placed_buffer_live_allocation_bytes",
            "gpu_shared_bytes",
            "private_commit_bytes",
            "gpu_buffer_pool_reserved_bytes",
            "upload_buffer_pool_active_bytes",
            "readback_buffer_pool_free_bytes",
            "shared_buffer_pool_free_bytes",
            "texture_pool_reserved_bytes",
            "render_target_pool_active_bytes",
            "small_texture_pool_free_bytes",
            "gpu_buffer_pool_blocks",
            "upload_buffer_pool_free_ranges",
            "texture_pool_smallest_free_bytes",
            "small_texture_pool_largest_free_bytes",
            "render_target_pool_fragmented_min_bytes",
            "rt_position_address_pool_free_ranges",
            "rt_structure_pool_fragmented_min_bytes",
            "buffer_idle_blocks_released",
            "available_system_ram_bytes",
            "ram_spare_timeout_ms",
            "game_wc_pool_active_bytes",
            "rt_position_address_pool_active_bytes",
            "rt_structure_pool_reserved_bytes",
            "list_scratch_pool_free_bytes",
        ] {
            assert!(columns.contains(&field));
        }
        let field = |name| columns.iter().position(|v| *v == name).unwrap();
        for frame in ["100", "120"] {
            let row: Vec<_> = lines.next().unwrap().split('\t').collect();
            assert_eq!(row.len(), columns.len());
            assert_eq!(row[field("frame")], frame);
            for pool in ["gpu_buffer_pool", "upload_buffer_pool", "readback_buffer_pool", "shared_buffer_pool"] {
                let bytes = ["reserved", "active", "free"].map(|kind| {
                    let name = format!("{pool}_{kind}_bytes");
                    let index = columns.iter().position(|v| *v == name).unwrap();
                    row[index].parse::<u64>().unwrap()
                });
                assert_eq!(bytes[0], bytes[1] + bytes[2]);
            }
            assert!(row[field("private_commit_bytes")].parse::<u64>().unwrap() > 0);
        }
        assert_eq!(lines.next(), None);
    }

    #[test]
    fn allocation_ends_only_after_last_owner_releases_it() {
        let counts = Counts::default();
        let allocation = std::sync::Arc::new(counts.allocate(4096));
        let in_flight = allocation.clone();
        let second = counts.allocate(2048);
        drop(allocation);
        assert_eq!(counts.made.load(Relaxed), 2);
        assert_eq!(counts.live_bytes.load(Relaxed), 6144);
        drop(in_flight);
        assert_eq!(counts.freed.load(Relaxed), 1);
        assert_eq!(counts.live_bytes.load(Relaxed), 2048);
        drop(second);
        assert_eq!(counts.freed.load(Relaxed), 2);
        assert_eq!(counts.live_bytes.load(Relaxed), 0);
    }
}
