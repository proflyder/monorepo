#![forbid(unsafe_code)]

use std::error::Error;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use code_index_core::{Delta, Options, Postings, Query, Segment, Source, build, top_files};

type Outcome<T> = Result<T, Box<dyn Error>>;

const QUERY: &str = "how are expired leases returned to the scheduler queue";
const USAGE: &str = "measure build <root> <segment> [threads]
measure search <root> <segment> [threads] [query]
measure list <root> <segment> [threads]
measure repeat <runs> <parallel> <build|search|list> <root> <segment> [threads]";

fn main() -> Outcome<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments.as_slice() {
        ["repeat", runs, parallel, rest @ ..] => repeat(runs.parse()?, parallel.parse()?, rest),
        [
            mode @ ("build" | "search" | "list"),
            root,
            segment,
            rest @ ..,
        ] => {
            let default = if *mode == "build" { "8" } else { "4" };
            let threads = rest.first().unwrap_or(&default).parse()?;
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build_global()?;
            let source = Source::open(Path::new(root), &Options::default())?;
            match *mode {
                "build" => run_build(&source, Path::new(segment)),
                "list" => run_list(&source),
                _ => run_search(&source, Path::new(segment), rest.get(1).unwrap_or(&QUERY)),
            }
        }
        _ => Err(USAGE.into()),
    }
}

fn run_build(source: &Source, output: &Path) -> Outcome<()> {
    if output.exists() {
        std::fs::remove_file(output)?;
    }
    let start = Instant::now();
    let stats = build(source, output)?;
    report("total", start.elapsed());
    println!(
        "files {}\nchunks {}\nterms {}\nbytes {}",
        stats.files, stats.chunks, stats.terms, stats.bytes
    );
    Ok(())
}

fn run_list(source: &Source) -> Outcome<()> {
    let start = Instant::now();
    let listing = source.list()?;
    report("total", start.elapsed());
    println!(
        "files {}\nexcluded {}",
        listing.files.len(),
        listing.excluded.len()
    );
    Ok(())
}

fn run_search(source: &Source, path: &Path, query: &str) -> Outcome<()> {
    let query = Query::new(query);
    let start = Instant::now();
    let segment = path.exists().then(|| Segment::open(path)).transpose()?;
    let opened = Instant::now();
    let changes = source.changes(segment.as_ref())?;
    let fresh = Instant::now();
    let delta = Delta::build(source, segment.as_ref(), changes, &query)?;
    let merged = Instant::now();
    let postings = Postings::read(segment.as_ref(), &delta, &query)?;
    let decoded = Instant::now();
    let ranked = top_files(segment.as_ref(), &delta, &postings, &[10], |_| Some(0));
    let done = Instant::now();
    report("open", opened - start);
    report("freshness", fresh - opened);
    report("delta", merged - fresh);
    report("decode", decoded - merged);
    report("score", done - decoded);
    report("total", done - start);
    println!(
        "changed {}\nrechecked {}",
        delta.changed_files(),
        delta.rechecked_files()
    );
    for hit in &ranked.groups[0] {
        eprintln!("{:.3} {}:{}", hit.score, hit.path, hit.chunk_lines[0]);
    }
    Ok(())
}

fn report(name: &str, elapsed: Duration) {
    println!("{name}_ms {:.3}", elapsed.as_secs_f64() * 1000.0);
}

fn repeat(runs: usize, parallel: usize, arguments: &[&str]) -> Outcome<()> {
    let program = std::env::current_exe()?;
    let mut samples: Vec<(String, Vec<f64>)> = Vec::new();
    for _ in 0..runs {
        let start = Instant::now();
        let children = (0..parallel)
            .map(|_| {
                let mut child = Command::new("/usr/bin/time");
                child.arg(if cfg!(target_os = "macos") {
                    "-l"
                } else {
                    "-v"
                });
                child.arg(&program).args(arguments);
                child.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
            })
            .collect::<Result<Vec<_>, _>>()?;
        for child in children {
            let output = child.wait_with_output()?;
            let errors = String::from_utf8_lossy(&output.stderr);
            if !output.status.success() {
                return Err(errors.into_owned().into());
            }
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                if let Some((name, value)) = line.split_once(' ') {
                    push(&mut samples, name, value.parse()?);
                }
            }
            if let Some(peak) = peak_megabytes(&errors) {
                push(&mut samples, "peak_mb", peak);
            }
        }
        push(
            &mut samples,
            "batch_wall_ms",
            start.elapsed().as_secs_f64() * 1000.0,
        );
    }
    println!("{:<14} {:>10} {:>10} {:>10}", "metric", "p50", "p95", "max");
    for (name, mut values) in samples {
        values.sort_by(f64::total_cmp);
        let at = |share: f64| values[((values.len() as f64 * share).ceil() as usize).max(1) - 1];
        println!(
            "{name:<14} {:>10.2} {:>10.2} {:>10.2}",
            at(0.5),
            at(0.95),
            at(1.0)
        );
    }
    Ok(())
}

fn push(samples: &mut Vec<(String, Vec<f64>)>, name: &str, value: f64) {
    match samples.iter_mut().find(|(known, _)| known == name) {
        Some((_, values)) => values.push(value),
        None => samples.push((name.to_owned(), vec![value])),
    }
}

fn peak_megabytes(report: &str) -> Option<f64> {
    report.lines().find_map(|line| {
        let line = line.trim();
        if let Some(bytes) = line.strip_suffix("peak memory footprint") {
            return bytes.trim().parse::<f64>().ok().map(|bytes| bytes / 1e6);
        }
        let kilobytes = line.strip_prefix("Maximum resident set size (kbytes):")?;
        kilobytes
            .trim()
            .parse::<f64>()
            .ok()
            .map(|kilobytes| kilobytes / 1e3)
    })
}
