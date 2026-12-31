//! `tune` and `real`: the scans as they are. `tune` runs our cleaner over a grid of threshold and
//! grow; `real` runs ours at a few settings and nkscan, and also measures what they change outside
//! dust.

use std::path::Path;

use crate::cleaners::{ours, run, Cleaner};
use crate::manifest::Entry;
use crate::metrics::{Damage, DAMAGE_HEADER};
use crate::output::{field, write_csv};
use crate::outside::{self, Original};
use crate::prepare::Prepared;
use crate::scan::image;
use crate::spots::{rows, Spot, CONTRAST, SPOT_HEADER};
use crate::Result;

/// The thresholds of the grid: 0.1 to 0.6 in steps of 0.05.
pub fn thresholds() -> impl Iterator<Item = f32> {
    (2..=12).map(|i| i as f32 / 20.0)
}
pub const GROW: [u32; 4] = [0, 1, 2, 3];

const COUNTS_HEADER: &str = "scan,role,stock,spots,flat,lighter,darker";

fn counts(out: &Path, p: &Prepared, spots: &[Spot]) -> Result<()> {
    let flat = || spots.iter().filter(|s| s.flat());
    let row = format!(
        "{},{},{},{},{},{},{}",
        field(&p.entry.id),
        field(&p.entry.role),
        field(&p.entry.stock),
        spots.len(),
        flat().count(),
        flat().filter(|s| s.contrast > CONTRAST).count(),
        flat().filter(|s| s.contrast < -CONTRAST).count()
    );
    write_csv(
        &out.join(format!("counts_{}.csv", p.entry.id)),
        COUNTS_HEADER,
        &[row],
    )
}

pub fn tune(entry: &Entry, out: &Path) -> Result<()> {
    let p = Prepared::load(entry)?;
    let spots = p.spots();
    let select = p.untouched();
    let ir = p.scan.ir_f32()?;
    let (id, role) = (field(&entry.id), field(&entry.role));
    let (mut spot_rows, mut damage_rows) = (Vec::new(), Vec::new());
    for threshold in thresholds() {
        for grow in GROW {
            let rgb = image(p.scan.width, p.scan.height, 3, &p.scan.rgb)?;
            let picture = p.conversion.picture(ours(rgb, &ir, threshold, grow)?.rgb)?;
            let name = format!("{threshold}/{grow}");
            spot_rows.extend(rows(&id, &role, &name, &spots, &picture));
            damage_rows.push(Damage::of(&p.picture, &picture, &select).row(&id, &role, &name));
        }
        eprintln!("{id}: threshold {threshold} done");
    }
    counts(out, &p, &spots)?;
    write_csv(
        &out.join(format!("tune_spots_{id}.csv")),
        SPOT_HEADER,
        &spot_rows,
    )?;
    write_csv(
        &out.join(format!("tune_damage_{id}.csv")),
        DAMAGE_HEADER,
        &damage_rows,
    )
}

pub fn real(entry: &Entry, out: &Path, chosen: (f32, u32)) -> Result<()> {
    let p = Prepared::load(entry)?;
    let spots = p.spots();
    let select = p.untouched();
    let (id, role) = (field(&entry.id), field(&entry.role));
    let original = Original::of(&p.picture, p.conversion.rect, select.clone(), &p.classes);
    let raw = p.scan.rgb_f32()?;
    let r = p.conversion.rect;
    let ladder = |threshold| Cleaner::Ours { threshold, grow: 1 };
    let mut cleaners = p.cleaners(chosen).to_vec();
    cleaners.extend([
        ("ours-0.4/1", ladder(0.4)),
        ("ours-0.3/1", ladder(0.3)),
        ("ours-0.2/1", ladder(0.2)),
        // The planes as stored, to show how much turning them matters.
        ("nkscan-unturned", Cleaner::Nkscan { transpose: false }),
    ]);
    let (mut spot_rows, mut damage_rows, mut outside_rows, mut status_rows) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (name, cleaner) in cleaners {
        let outcome = run(cleaner, &p.scan)?;
        let (mut moved, mut holder, mut rewritten) = (0u64, 0u64, 0u64);
        for y in 0..r.height {
            for x in 0..r.width {
                let i = r.index(x, y, p.scan.width);
                let relative = |c: usize| {
                    let old = raw.data[i * 3 + c];
                    ((outcome.rgb.data[i * 3 + c] - old) / old.max(1.0 / 65535.0)).abs()
                };
                if select[y * r.width + x] {
                    moved += u64::from((0..3).any(|c| relative(c) > 0.02));
                } else if p.regions.holder[i] {
                    holder += 1;
                    rewritten += u64::from((0..3).any(|c| relative(c) > 0.0));
                }
            }
        }
        status_rows.push(format!(
            "{id},{role},{name},{},{},{}",
            field(&outcome.status),
            outcome.reported,
            outcome.calibration.map_or(0.0, |c| c.0)
        ));
        let picture = p.conversion.picture(outcome.rgb)?;
        spot_rows.extend(rows(&id, &role, name, &spots, &picture));
        damage_rows.push(Damage::of(&p.picture, &picture, &select).row(&id, &role, name));
        if matches!(name, "ours-default" | "ours-chosen" | "nkscan") {
            let mut o = original.measure(&p.picture, &picture);
            (o.raw_moved, o.holder, o.holder_changed) = (moved, holder, rewritten);
            outside_rows.push(o.row(&id, &role, name));
        }
        eprintln!("{id}: {name} done");
    }
    counts(out, &p, &spots)?;
    write_csv(
        &out.join(format!("real_spots_{id}.csv")),
        SPOT_HEADER,
        &spot_rows,
    )?;
    write_csv(
        &out.join(format!("real_damage_{id}.csv")),
        DAMAGE_HEADER,
        &damage_rows,
    )?;
    write_csv(
        &out.join(format!("outside_{id}.csv")),
        outside::HEADER,
        &outside_rows,
    )?;
    write_csv(
        &out.join(format!("status_{id}.csv")),
        "scan,role,cleaner,status,reported,nk_c",
        &status_rows,
    )
}
