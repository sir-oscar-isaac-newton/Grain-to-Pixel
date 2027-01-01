//! `bench`: time and peak extra memory of each cleaner alone on one full frame. Each cleaner runs
//! in a process of its own, which reads ready planes straight into the buffers the cleaner takes,
//! so that nothing freed earlier can hide what the cleaner adds. The peak is the process's peak
//! working set, asked of Windows through PowerShell (no unsafe code needed).

use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use gtp_core::recipe::Dust;
use gtp_core::ImageF32;
use gtp_edit::remove_dust;
use rayon::prelude::*;

use crate::cleaners::{Cleaner, Planes};
use crate::manifest::Entry;
use crate::output::write_csv;
use crate::scan::Scan;
use crate::Result;

const HEADER: &str = "scan,cleaner,threads,width,height,median_ms,min_ms,max_ms,first_ms,\
input_bytes,extra_peak_bytes,prepare_ms,status";
const RUNS: usize = 5;

pub fn bench(entry: &Entry, out: &Path, tuned: (f32, u32)) -> Result<()> {
    let scan = Scan::load(&entry.path, entry.ir_path.as_deref())?;
    let dir = out.join("bench-planes");
    fs::create_dir_all(&dir)?;
    let nkscan = Cleaner::nkscan_for(&scan);
    let turned = matches!(nkscan, Cleaner::Nkscan { transpose: true });
    let start = Instant::now();
    let planes = Planes::of(&scan, turned);
    let prepare_ms = start.elapsed().as_secs_f64() * 1000.0;
    let write = |name: &str, data: &[u16]| {
        let bytes: Vec<u8> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
        fs::write(dir.join(name), bytes)
    };
    write("rgb", &scan.rgb)?;
    write("ir", &scan.ir)?;
    write("red", &planes.red)?;
    write("green", &planes.green)?;
    write("blue", &planes.blue)?;
    write("nkir", &planes.ir)?;
    let (width, height) = (scan.width, scan.height);
    drop((planes, scan));
    let default = Dust::default();
    let threads = rayon::current_num_threads();
    let mut rows = Vec::new();
    for (name, kind, threshold, grow, prepare) in [
        (
            "ours-default",
            "ours",
            default.threshold,
            default.grow_px,
            0.0,
        ),
        ("ours-chosen", "ours", tuned.0, tuned.1, 0.0),
        ("nkscan", "nkscan", 0.0, 0, prepare_ms),
    ] {
        let child = Command::new(std::env::current_exe()?)
            .arg("bench-child")
            .args(["--cleaner", kind])
            .arg("--dir")
            .arg(&dir)
            .args(["--shape", &format!("{width},{height},{}", u8::from(turned))])
            .args(["--tuned", &format!("{threshold},{grow}")])
            .output()?;
        let said = String::from_utf8_lossy(&child.stdout);
        let line = said
            .lines()
            .find_map(|l| l.strip_prefix("result,"))
            .ok_or_else(|| {
                format!(
                    "bench child failed: {}",
                    String::from_utf8_lossy(&child.stderr)
                )
            })?;
        let (figures, status) = line.rsplit_once(',').ok_or("bench child: no status")?;
        rows.push(format!(
            "{},{name},{threads},{width},{height},{figures},{prepare},{status}",
            entry.id
        ));
    }
    // Only the files made above.
    for name in ["rgb", "ir", "red", "green", "blue", "nkir"] {
        fs::remove_file(dir.join(name))?;
    }
    fs::remove_dir(&dir)?;
    write_csv(
        &out.join(format!("bench_{}_{threads}threads.csv", entry.id)),
        HEADER,
        &rows,
    )
}

/// A plane file read into its final buffer in pieces.
fn read<T>(path: &Path, samples: usize, convert: impl Fn(u16) -> T) -> Result<Vec<T>> {
    let mut file = fs::File::open(path)?;
    let mut out = Vec::with_capacity(samples);
    let mut buffer = vec![0u8; 1 << 20];
    while out.len() < samples {
        let n = ((samples - out.len()) * 2).min(buffer.len());
        file.read_exact(&mut buffer[..n])?;
        out.extend(
            buffer[..n]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&b| convert(u16::from_le_bytes(b))),
        );
    }
    Ok(out)
}

fn peak_working_set() -> Result<u64> {
    let script = format!("(Get-Process -Id {}).PeakWorkingSet64", std::process::id());
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().parse()?)
}

/// Runs `clean` once for the memory figure, then `RUNS` times for the time. `restore` puts the
/// input back and is not timed.
fn time(
    mut restore: impl FnMut(),
    mut clean: impl FnMut() -> Result<String>,
    input_bytes: usize,
) -> Result<()> {
    // Threads started before the baseline.
    let warm: u64 = (0..1_000_000u64).into_par_iter().sum();
    std::hint::black_box(warm);
    let before = peak_working_set()?;
    let start = Instant::now();
    let status = clean()?;
    let first = start.elapsed().as_secs_f64() * 1000.0;
    let extra = peak_working_set()?.saturating_sub(before);
    let mut times = Vec::new();
    for _ in 0..RUNS {
        restore();
        let start = Instant::now();
        clean()?;
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    println!(
        "result,{},{},{},{first},{input_bytes},{extra},{}",
        times[RUNS / 2],
        times[0],
        times[RUNS - 1],
        status.replace(',', ";")
    );
    Ok(())
}

pub fn child(
    kind: &str,
    dir: &Path,
    (width, height, turned): (usize, usize, bool),
    tuned: (f32, u32),
) -> Result<()> {
    let pixels = width * height;
    let float = |v: u16| f32::from(v) / 65535.0;
    if kind == "ours" {
        let pristine = read(&dir.join("rgb"), pixels * 3, float)?;
        let ir = ImageF32::new(
            width as u32,
            height as u32,
            1,
            read(&dir.join("ir"), pixels, float)?,
        )?;
        let image = std::cell::RefCell::new(ImageF32::new(
            width as u32,
            height as u32,
            3,
            pristine.clone(),
        )?);
        let dust = Dust {
            enabled: true,
            threshold: tuned.0,
            grow_px: tuned.1,
            ..Dust::default()
        };
        time(
            || image.borrow_mut().data.copy_from_slice(&pristine),
            || {
                let report = remove_dust(&mut image.borrow_mut(), &ir, &dust)?;
                Ok(format!(
                    "applied {}: {} pixels",
                    report.applied, report.masked
                ))
            },
            pixels * 16,
        )
    } else {
        let plane = |name: &str| read(&dir.join(name), pixels, |v| v);
        let pristine = [plane("red")?, plane("green")?, plane("blue")?];
        let (rows, cols) = if turned {
            (width, height)
        } else {
            (height, width)
        };
        let planes = std::cell::RefCell::new(Planes {
            red: pristine[0].clone(),
            green: pristine[1].clone(),
            blue: pristine[2].clone(),
            ir: plane("nkir")?,
            rows,
            cols,
            transposed: turned,
        });
        time(
            || {
                let p = &mut *planes.borrow_mut();
                p.red.copy_from_slice(&pristine[0]);
                p.green.copy_from_slice(&pristine[1]);
                p.blue.copy_from_slice(&pristine[2]);
            },
            || {
                let done = planes.borrow_mut().clean()?;
                Ok(format!("rebuilt {} pixels", done.rebuilt))
            },
            pixels * 8,
        )
    }
}
