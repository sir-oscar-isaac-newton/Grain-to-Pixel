//! What every command needs of a scan before it cleans anything.

use gtp_core::FilmType;

use crate::cleaners::Cleaner;
use crate::convert::{Conversion, Rgb8};
use crate::manifest::Entry;
use crate::metrics::untouched;
use crate::regions::{Classes, Regions};
use crate::rng::Rng;
use crate::scan::Scan;
use crate::spots::{find, Spot};
use crate::synth::{generate, Artificial, Ground, OPTICS};
use crate::Result;

pub struct Prepared {
    pub entry: Entry,
    pub scan: Scan,
    pub conversion: Conversion,
    /// The conversion of the original, uncleaned.
    pub picture: Rgb8,
    pub regions: Regions,
    pub classes: Classes,
}

impl Prepared {
    pub fn load(entry: &Entry) -> Result<Prepared> {
        let scan = Scan::load(&entry.path, entry.ir_path.as_deref())?;
        let conversion = Conversion::find(scan.rgb_f32()?, FilmType::ColorNegative)?;
        let picture = conversion.picture(scan.rgb_f32()?)?;
        let regions = Regions::of(&scan);
        let classes = Classes::of(&picture, conversion.rect);
        Ok(Prepared {
            entry: entry.clone(),
            scan,
            conversion,
            picture,
            regions,
            classes,
        })
    }

    pub fn spots(&self) -> Vec<Spot> {
        find(
            &self.regions,
            &self.picture,
            self.conversion.rect,
            self.scan.width,
        )
    }

    /// The picture's pixels off natural dust and holder.
    pub fn untouched(&self) -> Vec<bool> {
        untouched(
            self.conversion.rect,
            self.scan.width,
            &self.regions.excluded,
        )
    }

    /// The artificial dust for this scan: the same for the same seed.
    pub fn dust(&self, seed: u64) -> Artificial {
        let mut rng = Rng::new(seed, &self.entry.id);
        let detailed = |x, y| self.classes.detailed(x, y);
        let ground = Ground {
            width: self.scan.width,
            height: self.scan.height,
            rect: self.conversion.rect,
            blocked: &self.regions.excluded,
            detailed: &detailed,
        };
        generate(&ground, OPTICS, &mut rng)
    }

    /// The cleaners compared everywhere: ours at its default and at the chosen setting, and
    /// nkscan.
    pub fn cleaners(&self, chosen: (f32, u32)) -> [(&'static str, Cleaner); 3] {
        [
            ("ours-default", Cleaner::ours_default()),
            (
                "ours-chosen",
                Cleaner::Ours {
                    threshold: chosen.0,
                    grow: chosen.1,
                },
            ),
            ("nkscan", Cleaner::nkscan_for(&self.scan)),
        ]
    }
}
