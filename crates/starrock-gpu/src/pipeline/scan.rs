//! Replay saved descriptions on the host device without running the title.
//! Keep one result per exact state, including masked variants and failures.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::num::NonZeroUsize;
use std::os::windows::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::{blobs, created, host::HostPipeline, make, measured};

struct Job {
    item: usize,
    key: String,
    quad: bool,
}

struct Timing {
    kind: &'static str,
    driver: Duration,
    ready: Duration,
}

impl Timing {
    fn missing(kind: &'static str) -> Self {
        Self { kind, driver: Duration::ZERO, ready: Duration::ZERO }
    }
}

fn jobs(list: &[created::Listed]) -> Vec<Job> {
    let observed = created::quads();
    let targets = created::quad_targets(list, &observed);
    let mut keys = HashSet::new();
    let mut jobs = Vec::new();
    for (item, p) in list.iter().enumerate() {
        let key = p.key();
        if !keys.insert(key.clone()) {
            continue;
        }
        if observed.contains(&key)
            || p.graphics()
                .is_some_and(|g| targets.contains(&g.target_set()))
        {
            let masked = make::quad_key(&key);
            if keys.insert(masked.clone()) {
                jobs.push(Job {
                    item,
                    key: masked,
                    quad: true,
                });
            }
        }
        jobs.push(Job {
            item,
            key,
            quad: false,
        });
    }
    jobs
}

fn measure(
    job: &Job,
    p: &created::Listed,
    containers: &std::collections::HashMap<String, Vec<u8>>,
) -> Timing {
    let shaders: Option<Vec<_>> = p
        .shaders
        .iter()
        .map(|(stage, hash)| {
            containers
                .get(hash)
                .map(|bytes| super::shader(stage, bytes))
        })
        .collect();
    let Some(shaders) = shaders else {
        return Timing::missing("missing_shader");
    };
    let graphics = p.graphics();
    let build = || {
        blobs::take_driver_time();
        let started = Instant::now();
        let pipeline = HostPipeline::new(&shaders, graphics.as_deref(), job.quad)?;
        // A draw also waits for shader preparation, cache reads and host setup.
        // Stop once the pipeline is usable, before destroying the scanner's copy.
        let ready = started.elapsed();
        let (kind, driver) = blobs::take_driver_time()?;
        drop(pipeline);
        Some(Timing { kind, driver, ready })
    };
    match build() {
        // A first compile can cost much more than loading its saved blob.
        // Reopen it through the same cache used by the game to measure the latter.
        Some(first) if first.kind == "created" => build().unwrap_or(first),
        Some(time) => time,
        None => Timing::missing("unavailable"),
    }
}

/// Publish a complete report atomically. Ordinary launches keep using the
/// last complete report while a scan runs or if one is interrupted.
pub fn scan_pipelines(workers: NonZeroUsize) -> io::Result<()> {
    let dir = blobs::dir().ok_or_else(|| io::Error::other("no pipeline cache configured"))?;
    std::fs::create_dir_all(dir)?;
    let _lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(dir.join("pipeline-scan.lock"))?;
    let list = created::list();
    let containers = created::containers();
    if list.is_empty() || containers.is_empty() {
        return Err(io::Error::other(
            "no saved pipelines or shader containers; start the game first",
        ));
    }
    crate::host::host().ok_or_else(|| io::Error::other("no D3D12 device"))?;
    let jobs = jobs(&list);
    let total = jobs.len();
    let workers = workers
        .get()
        .min(std::thread::available_parallelism()?.get())
        .min(total);
    let next = AtomicUsize::new(0);
    let started = Instant::now();
    let work = dir.join("pipeline-scan.in-progress.tsv");
    let mut output = BufWriter::new(File::create(&work)?);
    writeln!(output, "key\tresult\tdriver_us\tready_us")?;
    println!("Scanning {total} unique pipelines and variants with {workers} workers");
    let mut slow = 0usize;
    let mut cached = 0usize;
    let mut completed = 0usize;
    std::thread::scope(|scope| -> io::Result<()> {
        let (send, results) = mpsc::sync_channel(workers * 2);
        for _ in 0..workers {
            let send = send.clone();
            let (next, jobs, list, containers) = (&next, &jobs, &list, &containers);
            scope.spawn(move || {
                while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let time = measure(job, &list[job.item], containers);
                    if send.send((&job.key, time)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(send);
        for (key, time) in results {
            writeln!(output, "{key}\t{}\t{}\t{}", time.kind, time.driver.as_micros(), time.ready.as_micros())?;
            completed += 1;
            cached += usize::from(time.kind == "cached");
            slow += usize::from(time.kind == "cached" && time.ready >= Duration::from_millis(50));
            if completed % 500 == 0 {
                output.flush()?;
                println!(
                    "{completed}/{total} scanned, {slow} slow cached loads, elapsed {:.0}s",
                    started.elapsed().as_secs_f64()
                );
            }
        }
        Ok(())
    })?;
    if completed != total || cached == 0 {
        return Err(io::Error::other(format!(
            "incomplete scan: {completed}/{total} results, {cached} cached loads"
        )));
    }
    output.flush()?;
    output.get_ref().sync_all()?;
    drop(output);
    std::fs::rename(work, dir.join(measured::SCAN))?;
    blobs::end();
    println!(
        "Complete: {total} results, {cached} cached, {slow} slow; report {}",
        dir.join(measured::SCAN).display()
    );
    Ok(())
}
