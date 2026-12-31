//! `limits`: films and planes the cleaners were not made for, and images too small for them.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use gtp_core::FilmType;

use crate::cleaners::{run, Cleaner};
use crate::convert::Conversion;
use crate::manifest::Entry;
use crate::metrics::{untouched, Damage, Left};
use crate::output::{field, write_csv};
use crate::prepare::Prepared;
use crate::scan::Scan;
use crate::Result;

const HEADER: &str = "scan,case,cleaner,status,reported,scan_pixels,changed,untouched,over2,over5,\
damage_sum,visible,before,after,over2_after,over5_after,after_own,over5_own";
const TINY_HEADER: &str = "width,height,cleaner,status,reported,changed";

/// The scans standing in for other films and infrared planes, with the film type the conversion
/// is found for.
fn variants(p: &Prepared) -> Vec<(&'static str, Scan, FilmType)> {
    let scan = &p.scan;
    let base = p.conversion.base.map(|b| f64::from(b) * 65535.0);
    let with_ir = |f: &dyn Fn(usize, u16) -> f64| {
        let mut out = scan.clone();
        for (i, v) in out.ir.iter_mut().enumerate() {
            *v = f(i, *v).clamp(0.0, 65535.0) as u16;
        }
        out
    };
    // Silver: a neutral negative (the green plane three times) whose infrared falls with its own
    // density.
    let silver = |share: f64| {
        let mut out = with_ir(&|i, ir| {
            let density = (f64::from(scan.rgb[i * 3 + 1]).max(1.0) / base[1]).min(1.0);
            f64::from(ir) * density.powf(share)
        });
        for pixel in out.rgb.as_chunks_mut::<3>().0 {
            *pixel = [pixel[1]; 3];
        }
        out
    };
    let mut all = vec![
        ("colour-negative", scan.clone(), FilmType::ColorNegative),
        ("silver-bw", silver(0.8), FilmType::BwSilver),
        ("silver-bw-weak", silver(0.3), FilmType::BwSilver),
        (
            "kodachrome-like-ir",
            with_ir(&|i, ir| {
                let cyan = (f64::from(scan.rgb[i * 3]).max(1.0) / base[0]).min(1.0);
                f64::from(ir) * cyan.powf(0.35)
            }),
            FilmType::ColorNegative,
        ),
    ];
    for (name, share) in [("ir-at-50%", 0.5), ("ir-at-20%", 0.2), ("ir-at-10%", 0.1)] {
        all.push((
            name,
            with_ir(&|_, ir| f64::from(ir) * share),
            FilmType::ColorNegative,
        ));
    }
    all.push(("ir-zero", with_ir(&|_, _| 0.0), FilmType::ColorNegative));
    all.push(("ir-flat", with_ir(&|_, _| 57000.0), FilmType::ColorNegative));
    // Clear film only on the last 40 % of the lines.
    all.push((
        "ir-mostly-dark",
        with_ir(&|i, ir| {
            if i / scan.width < scan.height * 6 / 10 {
                f64::from(ir) * 0.08
            } else {
                f64::from(ir)
            }
        }),
        FilmType::ColorNegative,
    ));
    all
}

fn cleaners(scan: &Scan, chosen: (f32, u32)) -> [(&'static str, Cleaner); 3] {
    [
        ("ours-default", Cleaner::ours_default()),
        (
            "ours-chosen",
            Cleaner::Ours {
                threshold: chosen.0,
                grow: chosen.1,
            },
        ),
        ("nkscan", Cleaner::nkscan_for(scan)),
    ]
}

pub fn limits(entry: &Entry, out: &Path, chosen: (f32, u32), seed: u64) -> Result<()> {
    let p = Prepared::load(entry)?;
    let dust = p.dust(seed);
    let mut rows = Vec::new();
    for (case_name, scan, film) in variants(&p) {
        let conversion = Conversion::find(scan.rgb_f32()?, film)?;
        let picture = conversion.picture(scan.rgb_f32()?)?;
        let rect = conversion.rect;
        let select = untouched(rect, scan.width, &p.regions.excluded);
        let under = dust.under(scan.pixels(), false);
        let under: Vec<bool> = (0..rect.width * rect.height)
            .map(|q| under[rect.index(q % rect.width, q / rect.width, scan.width)])
            .collect();
        let dusty_scan = dust.apply(&scan, conversion.base, None);
        let dusty = conversion.picture(dusty_scan.rgb_f32()?)?;
        let original = scan.rgb_f32()?;
        for (name, cleaner) in cleaners(&scan, chosen) {
            // Without added dust: how much it changes.
            let outcome = run(cleaner, &scan)?;
            let changed = outcome
                .rgb
                .data
                .chunks(3)
                .zip(original.data.chunks(3))
                .filter(|(a, b)| a != b)
                .count();
            let own = conversion.picture(outcome.rgb)?;
            let damage = Damage::of(&picture, &own, &select);
            // With the artificial dust: how much of it goes.
            let cleaned = conversion.picture(run(cleaner, &dusty_scan)?.rgb)?;
            let left = Left::of(&picture, &dusty, &cleaned, &own, &under);
            rows.push(format!(
                "{},{case_name},{name},{},{},{},{changed},{},{},{},{},{}",
                entry.id,
                field(&outcome.status),
                outcome.reported,
                scan.pixels(),
                damage.pixels,
                damage.over2,
                damage.over5,
                damage.sum,
                left.fields()
            ));
        }
        eprintln!("{case_name} done");
    }
    write_csv(&out.join(format!("limits_{}.csv", entry.id)), HEADER, &rows)?;
    write_csv(&out.join("tiny.csv"), TINY_HEADER, &tiny(chosen))
}

/// Flat scans of a few pixels with one dark infrared pixel in the middle.
fn tiny(tuned: (f32, u32)) -> Vec<String> {
    let mut rows = Vec::new();
    for (width, height) in [
        (1, 1),
        (2, 2),
        (5, 5),
        (8, 8),
        (16, 16),
        (64, 64),
        (3, 200),
        (200, 3),
        (300, 300),
    ] {
        let mut scan = Scan {
            width,
            height,
            rgb: vec![20000; width * height * 3],
            ir: vec![58000; width * height],
        };
        let middle = height / 2 * width + width / 2;
        scan.ir[middle] = 10000;
        scan.rgb[middle * 3..middle * 3 + 3].fill(4000);
        for (name, cleaner) in cleaners(&scan, tuned) {
            let result = catch_unwind(AssertUnwindSafe(|| run(cleaner, &scan)));
            let (status, reported, changed) = match result {
                Ok(Ok(o)) => {
                    let changed = o
                        .rgb
                        .data
                        .iter()
                        .zip(&scan.rgb)
                        .filter(|(&a, &b)| a != f32::from(b) / 65535.0)
                        .count()
                        / 3;
                    (o.status, o.reported, changed)
                }
                Ok(Err(e)) => (format!("error: {e}"), 0, 0),
                Err(_) => ("panic".to_string(), 0, 0),
            };
            rows.push(format!(
                "{width},{height},{name},{},{reported},{changed}",
                field(&status)
            ));
        }
    }
    rows
}
