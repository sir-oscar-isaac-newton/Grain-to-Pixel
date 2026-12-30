//! Each pair of the manifest read once: from the cache, or measured from its two files and kept.
//! Today's points are those of the roll's film base, as the app's import finds it.

use gtp_app::{BaseEstimate, FrameHint};
use gtp_core::{AppError, ErrorCode, FilmFormat, FrameKind, ImageF32};
use gtp_io::{read_tiff16_single_strip, Limits};

use crate::manifest::{Manifest, Pair, Source};
use crate::points::cache::{file_key, Cache, Entry, FileKey, CACHE_VERSION};
use crate::points::data::{Cell, Frame};
use crate::points::model::{density, Points};
use crate::points::sample::{self, Measured, SampleCell};
use crate::report::{given_base, is_trusted, load_frame, roll_base, MIN_SCORE};

/// A frame with fewer cells than this is left out.
const MIN_CELLS: usize = 100;

fn scan_path(pair: &Pair) -> Result<&std::path::PathBuf, AppError> {
    match &pair.source {
        Source::Scan(path) => Ok(path),
        Source::Triplet(_) => Err(AppError::new(
            ErrorCode::InvalidInput,
            "The points are measured on scans, not on camera triplets.",
        )
        .with_details(pair.name.clone())),
    }
}

/// `err` with the pair's name in its details.
pub fn named(pair: &Pair, err: AppError) -> AppError {
    AppError::new(err.code, err.message).with_details(format!(
        "{}: {}",
        pair.name,
        err.details.unwrap_or_default()
    ))
}

fn proxy_of(pair: &Pair) -> Result<(ImageF32, ImageF32), AppError> {
    let scan = load_frame(pair, None)?;
    let proxy = sample::proxy_of(&scan)?;
    Ok((scan, proxy))
}

/// One pair read for the first time: what it says by itself, and its proxy, which waits for the
/// roll's film base.
struct Waiting {
    index: usize,
    scan: FileKey,
    reference: FileKey,
    measured: Measured,
    proxy: ImageF32,
}

/// The entry of every pair of `pairs`, in their order: from the cache, or measured and stored.
/// Today's points are those of the roll's film base, found as the report finds it.
pub fn collect(
    manifest: &Manifest,
    pairs: &[&Pair],
    cache: Option<&Cache>,
    note: &mut dyn FnMut(&str),
) -> Result<Vec<Entry>, AppError> {
    let hint = (manifest.format != FilmFormat::Mm35).then(|| FrameHint {
        aspect: manifest.format.aspect(),
        size: None,
    });
    let kind = FrameKind::ScanRgbIr;
    let mut entries: Vec<Option<Entry>> = pairs.iter().map(|_| None).collect();
    let mut rolls: Vec<&str> = Vec::new();
    for pair in pairs {
        if !rolls.contains(&pair.roll.as_str()) {
            rolls.push(&pair.roll);
        }
    }
    let finish = |waiting: Waiting, base: BaseEstimate| -> Result<(usize, Entry), AppError> {
        let today = sample::today(&waiting.proxy, base, is_trusted(&base), kind, hint)?;
        let entry = Entry {
            version: CACHE_VERSION,
            scan: waiting.scan,
            reference: waiting.reference,
            measured: waiting.measured,
            today,
        };
        if let Some(cache) = cache {
            cache.store(&entry)?;
        }
        Ok((waiting.index, entry))
    };
    for roll in rolls {
        let members: Vec<usize> = (0..pairs.len())
            .filter(|&i| pairs[i].roll == roll)
            .collect();
        let mut estimates = Vec::new();
        let mut waiting: Vec<Waiting> = Vec::new();
        let base_of = |estimates: &[BaseEstimate]| {
            manifest
                .film_base
                .map(given_base)
                .or_else(|| roll_base(estimates))
                .ok_or_else(|| AppError::internal("no film base was measured"))
        };
        for &i in &members {
            let pair = pairs[i];
            let scan = file_key(scan_path(pair)?)?;
            let reference = file_key(&pair.reference)?;
            if let Some(entry) = cache.and_then(|c| c.load(&scan, &reference)) {
                estimates.push(entry.measured.own());
                entries[i] = Some(entry);
            } else {
                note(&format!("reading {}", pair.name));
                let (image, proxy) = proxy_of(pair).map_err(|e| named(pair, e))?;
                let tiff = read_tiff16_single_strip(&pair.reference, &Limits::default())
                    .map_err(|e| named(pair, e))?;
                let measured = sample::measure(&image, &proxy, &tiff, kind, hint)
                    .map_err(|e| named(pair, e))?;
                estimates.push(measured.own());
                waiting.push(Waiting {
                    index: i,
                    scan,
                    reference,
                    measured,
                    proxy,
                });
            }
            // Once the roll's base is trusted it does not change: finish what waits for it.
            let base = base_of(&estimates)?;
            if is_trusted(&base) {
                for w in waiting.drain(..) {
                    let (at, entry) = finish(w, base)?;
                    entries[at] = Some(entry);
                }
            }
        }
        let base = base_of(&estimates)?;
        for w in waiting.drain(..) {
            let (at, entry) = finish(w, base)?;
            entries[at] = Some(entry);
        }
        note(&format!(
            "{roll}: film base {:?}, confidence {:.2}",
            base.rgb, base.confidence
        ));
        // A cached entry whose points are of another base is measured again.
        for &i in &members {
            let Some(entry) = entries[i].as_mut() else {
                continue;
            };
            if entry.today.base != base.rgb || entry.today.trusted != is_trusted(&base) {
                note(&format!("today's points again for {}", pairs[i].name));
                let (_, proxy) = proxy_of(pairs[i]).map_err(|e| named(pairs[i], e))?;
                entry.today = sample::today(&proxy, base, is_trusted(&base), kind, hint)?;
                if let Some(cache) = cache {
                    cache.store(entry)?;
                }
            }
        }
    }
    entries
        .into_iter()
        .map(|e| e.ok_or_else(|| AppError::internal("a pair was not measured")))
        .collect()
}

/// The frame of a pair's entry, without the cells more uneven than `max_spread`.
pub fn frame_of(pair: &Pair, entry: &Entry, max_spread: f32) -> Frame {
    let base = entry.today.base;
    let cell = |c: &SampleCell| Cell {
        density: std::array::from_fn(|i| density(c.t[i], base[i])),
        lab: c.lab,
        col: c.at[0],
        row: c.at[1],
    };
    let measured_cells = &entry.measured.grid.cells;
    let cells: Vec<Cell> = measured_cells
        .iter()
        .filter(|c| c.spread <= max_spread)
        .map(cell)
        .collect();
    let left_out = match entry.measured.score {
        None => Some("left out: could not be registered".to_string()),
        Some(s) if s < MIN_SCORE => Some(format!("left out: registration below {MIN_SCORE}")),
        Some(_) if cells.len() < MIN_CELLS => Some(format!("left out: only {} cells", cells.len())),
        Some(_) => None,
    };
    Frame {
        name: pair.name.clone(),
        roll: pair.roll.clone(),
        set: pair.set,
        base,
        cells,
        seen: measured_cells.iter().map(cell).collect(),
        today: Points {
            black: entry.today.black.map(f64::from),
            white: entry.today.white.map(f64::from),
        },
        levels: std::array::from_fn(|i| {
            let above = f64::from(base[i].max(1e-6)).log10();
            entry.today.levels[i]
                .iter()
                .map(|raw| f64::from(*raw) + above)
                .collect()
        }),
        left_out,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use gtp_core::testing::synthetic::{self, Params, Pattern};
    use gtp_core::testing::TempDir;
    use gtp_io::{from_f32_linear, write_tiff16, Compression};

    use super::*;
    use crate::manifest::Set;
    use crate::points::sample::{Cells, Today};

    /// A synthetic LS-50 scan written to `path`.
    fn scan_at(path: &Path) -> [f32; 3] {
        let s = synthetic::negative(
            3,
            &Params {
                width: 300,
                height: 200,
                rebate: [12; 4],
                pattern: Pattern::Blobs,
                ..Params::default()
            },
        )
        .unwrap();
        write_tiff16(path, &from_f32_linear(&s.image), Compression::None).unwrap();
        s.truth.base
    }

    fn pair(dir: &TempDir, name: &str, roll: &str) -> Pair {
        Pair {
            name: name.into(),
            roll: roll.into(),
            source: Source::Scan(dir.join(format!("{name}.tif"))),
            reference: dir.join("positive.tif"),
            set: Set::First,
        }
    }

    /// A cache entry of `pair` whose frame says `own` about the base and whose points are those
    /// of `of`.
    fn cached(cache: &Cache, pair: &Pair, own: ([f32; 3], f32), of: [f32; 3]) -> Entry {
        let entry = Entry {
            version: CACHE_VERSION,
            scan: file_key(scan_path(pair).unwrap()).unwrap(),
            reference: file_key(&pair.reference).unwrap(),
            measured: Measured {
                own_base: own.0,
                own_confidence: own.1,
                score: Some(0.9),
                refined: None,
                placement: None,
                grid: Cells::default(),
            },
            today: Today {
                base: of,
                trusted: true,
                black: [9.0; 3],
                white: [10.0; 3],
                crop: [0.0, 0.0, 1.0, 1.0],
                levels: Default::default(),
            },
        };
        cache.store(&entry).unwrap();
        entry
    }

    #[test]
    fn todays_points_are_of_the_rolls_base_and_a_stale_entry_is_measured_again() {
        let dir = TempDir::new("points-collect");
        let truth = scan_at(&dir.join("positive.tif"));
        // Files that are only looked at, never read, while their entries hold.
        for name in ["a1", "a2", "b1", "c1"] {
            std::fs::write(dir.join(format!("{name}.tif")), name).unwrap();
        }
        scan_at(&dir.join("b2.tif"));
        scan_at(&dir.join("c2.tif"));
        let pairs = [
            pair(&dir, "a1", "A"),
            pair(&dir, "a2", "A"),
            pair(&dir, "b1", "B"),
            pair(&dir, "b2", "B"),
            pair(&dir, "c1", "C"),
            pair(&dir, "c2", "C"),
        ];
        let cache = Cache::open(&dir.join("cache")).unwrap();
        let roll_a = [0.7, 0.4, 0.2];
        let roll_b = truth.map(|v| v * 0.9);
        let roll_c = truth.map(|v| v * 0.8);
        // Roll A: the first frame's base is a guess, the second's holds for both.
        let a1 = cached(&cache, &pairs[0], ([0.5; 3], 0.0), roll_a);
        let a2 = cached(&cache, &pairs[1], (roll_a, 1.0), roll_a);
        // Roll B: one frame known, one read now, which takes the roll's base, not its own.
        cached(&cache, &pairs[2], (roll_b, 1.0), roll_b);
        // Roll C: an entry whose points are of another base than the roll's.
        cached(&cache, &pairs[4], (roll_c, 1.0), roll_c);
        cached(&cache, &pairs[5], (roll_c, 1.0), [0.1; 3]);

        let manifest = Manifest {
            format: FilmFormat::Mm35,
            film_base: None,
            flat_field: None,
            pairs: pairs.to_vec(),
        };
        let chosen: Vec<&Pair> = manifest.pairs.iter().collect();
        let mut notes = Vec::new();
        let entries = collect(&manifest, &chosen, Some(&cache), &mut |n| {
            notes.push(n.to_string())
        })
        .unwrap();
        assert_eq!(entries[..2], [a1, a2]);
        assert_eq!(entries[3].today.base, roll_b);
        assert_ne!(entries[3].measured.own_base, roll_b);
        let fresh = &entries[5];
        assert_eq!(fresh.today.base, roll_c);
        assert!(fresh.today.black.iter().all(|v| *v < 5.0), "{fresh:?}");
        assert_eq!(
            cache.load(&fresh.scan, &fresh.reference).as_ref(),
            Some(fresh)
        );
        assert!(notes.iter().any(|n| n == "today's points again for c2"));
    }
}
