//! `synth`: how the artificial dust compares with the real in the raw planes, and what each cleaner
//! leaves of it at several infrared to visible density ratios.

use std::path::Path;

use crate::cleaners::{run, Cleaner};
use crate::manifest::Entry;
use crate::metrics::{Left, LEFT_FIELDS};
use crate::output::{field, write_csv};
use crate::prepare::Prepared;
use crate::profile::{self, describe};
use crate::regions::Regions;
use crate::spots::{find, rows, Spot, SPOT_HEADER};
use crate::Result;

/// The spread of ratios the dust is made with, then each ratio of the sensitivity table.
pub const RATIOS: [(&str, Option<f32>); 5] = [
    ("spread", None),
    ("0.9", Some(0.9)),
    ("1.0", Some(1.0)),
    ("1.3", Some(1.3)),
    ("1.6", Some(1.6)),
];

pub fn synth(entry: &Entry, out: &Path, chosen: (f32, u32), seed: u64) -> Result<()> {
    let p = Prepared::load(entry)?;
    let (id, role) = (field(&entry.id), field(&entry.role));
    let (w, rect) = (p.scan.width, p.conversion.rect);
    let dust = p.dust(seed);
    eprintln!(
        "{id}: {} pieces, {} unplaced",
        dust.items.len(),
        dust.unplaced
    );
    let mut shapes: Vec<String> = p
        .spots()
        .iter()
        .filter(|s| s.flat())
        .map(|s| {
            let shape = describe(s, rect.width, rect, &p.scan, &p.regions.flat);
            profile::row(&id, &role, "real", &shape)
        })
        .collect();
    let mut cleaners = vec![("none", Cleaner::Nothing)];
    cleaners.extend(p.cleaners(chosen));
    // What each cleaner makes of the original.
    let own = cleaners
        .iter()
        .map(|&(_, c)| p.conversion.picture(run(c, &p.scan)?.rgb))
        .collect::<Result<Vec<_>>>()?;
    // The dust's pixels in the picture: the dust of the totals, and the emulsion scratches.
    let in_picture = |mask: Vec<bool>| -> Vec<bool> {
        (0..rect.width * rect.height)
            .map(|q| mask[rect.index(q % rect.width, q / rect.width, w)])
            .collect()
    };
    let groups = [false, true].map(|emulsion| in_picture(dust.under(p.scan.pixels(), emulsion)));
    let (mut left_rows, mut spot_rows) = (Vec::new(), Vec::new());
    for (ratio, fixed) in RATIOS {
        let scan = dust.apply(&p.scan, p.conversion.base, fixed);
        let dusty = p.conversion.picture(scan.rgb_f32()?)?;
        // The spots of the dusted scan, found as the real ones are, that are artificial.
        let regions = Regions::of(&scan);
        let spots: Vec<Spot> = find(&regions, &dusty, rect, w)
            .into_iter()
            .filter(|s| 2 * s.pixels.iter().filter(|&&q| groups[0][q]).count() > s.pixels.len())
            .collect();
        if fixed.is_none() {
            shapes.extend(spots.iter().filter(|s| s.flat()).map(|s| {
                let shape = describe(s, rect.width, rect, &scan, &regions.flat);
                profile::row(&id, &role, "artificial", &shape)
            }));
        }
        for (n, &(name, cleaner)) in cleaners.iter().enumerate() {
            let picture = p.conversion.picture(run(cleaner, &scan)?.rgb)?;
            for (group, select) in ["dust", "emulsion"].iter().zip(&groups) {
                let left = Left::of(&p.picture, &dusty, &picture, &own[n], select);
                left_rows.push(format!(
                    "{id},{role},{ratio},{name},{group},{}",
                    left.fields()
                ));
            }
            spot_rows.extend(
                rows(&id, &role, name, &spots, &picture)
                    .into_iter()
                    .map(|row| format!("{ratio},{row}")),
            );
        }
        eprintln!("{id}: ratio {ratio} done");
    }
    write_csv(
        &out.join(format!("describe_{id}.csv")),
        profile::HEADER,
        &shapes,
    )?;
    write_csv(
        &out.join(format!("synth_left_{id}.csv")),
        &format!("scan,role,ratio,cleaner,group,{LEFT_FIELDS}"),
        &left_rows,
    )?;
    write_csv(
        &out.join(format!("synth_spots_{id}.csv")),
        &format!("ratio,{SPOT_HEADER}"),
        &spot_rows,
    )
}
