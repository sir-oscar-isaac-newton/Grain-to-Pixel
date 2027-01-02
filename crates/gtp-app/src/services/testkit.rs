//! A small library with synthetic frames, shared by the tests of the services that render.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gtp_core::recipe::Invert;
use gtp_core::testing::synthetic::{self, Params, Pattern};
pub(crate) use gtp_core::testing::TempDir;
use gtp_core::{Frame, FrameId, FrameKind, ImageF32, Recipe, RollId, SourceFile, SourceRole};
use gtp_io::{from_f32_linear, write_tiff16, Compression};

use crate::library_fs::{originals_rel, thumb_rel};
use crate::services::develop::DevelopService;
use crate::services::library::Library;
use crate::services::roll_frame::{roll_create, RollInput};

/// Yields until `done` is true, for a test that waits for another thread to get somewhere. Gives
/// up with a panic after a minute, so a broken service fails the test instead of hanging it.
pub(crate) fn wait_until(mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < until, "the other thread never got there");
        std::thread::yield_now();
    }
}

pub(crate) struct Fixture {
    pub(crate) dir: PathBuf,
    pub(crate) library: Arc<Library>,
    pub(crate) roll: RollId,
    pub(crate) service: Arc<DevelopService>,
    /// Last, so the folder goes after the library has closed its database.
    _temp: TempDir,
}

/// How far above the measured white point, in density, a scan's automatic white point is put
/// (ADR 0034). Written out here, so a change of the app's value shows in the tests.
pub(crate) const SCAN_MARGIN: f32 = 0.10;

/// The automatic points a scan gets for the measured `levels`.
pub(crate) fn with_scan_margin(mut levels: Invert) -> Invert {
    levels.white = levels.white.map(|white| white + SCAN_MARGIN);
    levels
}

/// A colour balance a library kept from before P-48: the app stores and applies none (ADR 0035).
pub(crate) const STORED_BALANCE: [f32; 3] = [7.0, -3.0, 5.0];

/// Puts [`STORED_BALANCE`] on `roll`, as an earlier version did.
pub(crate) fn store_balance(library: &Library, roll: RollId) {
    library
        .write(|c| c.store_roll_color_balance(roll, STORED_BALANCE))
        .unwrap();
}

/// The colour balance stored on `roll`.
pub(crate) fn balance_of(library: &Library, roll: RollId) -> Option<[f32; 3]> {
    library.read(|c| c.get_roll(roll)).unwrap().color_balance
}

/// The colour axes `[red_cyan, green_magenta, blue_yellow]` of `recipe`.
pub(crate) fn axes_of(recipe: &Recipe) -> [f32; 3] {
    let color = &recipe.color;
    [color.red_cyan, color.green_magenta, color.blue_yellow]
}

/// The pixels of the stored thumbnail of `frame`.
pub(crate) fn thumb_pixels(library: &Library, frame: FrameId) -> Vec<u8> {
    let jpeg = std::fs::read(library.resolve(&thumb_rel(frame)).unwrap()).unwrap();
    jpeg_decoder::Decoder::new(&jpeg[..]).decode().unwrap()
}

/// The film base of [`sprocket_scan`].
pub(crate) const SPROCKET_BASE: [f32; 3] = [0.76, 0.475, 0.304];
/// The edges of the picture of [`sprocket_scan`] (left, top, right, bottom as fractions).
pub(crate) const SPROCKET_PICTURE: [f32; 4] = [0.0, 0.14, 1.0, 0.86];

/// A 600 x 400 scan of a 35 mm frame with unclipped sprocket holes in the rebate above and below
/// its picture. The holes read as brighter than any film, so the frame's own base is a guess that
/// finds no frame.
pub(crate) fn sprocket_scan() -> ImageF32 {
    let mut data = Vec::with_capacity(600 * 400 * 3);
    for y in 0..400usize {
        for x in 0..600usize {
            let row = (14..42).contains(&y) || (358..386).contains(&y);
            if (56..344).contains(&y) {
                let density = 0.2 + 0.1 * ((x / 12 * 7 + y / 12 * 3) % 14) as f32;
                data.extend(SPROCKET_BASE.map(|b| b * 10f32.powf(-density)));
            } else if row && (5..27).contains(&(x % 53)) {
                data.extend([0.95; 3]);
            } else {
                data.extend(SPROCKET_BASE);
            }
        }
    }
    ImageF32::new(600, 400, 3, data).unwrap()
}

/// Adds a frame to a roll whose original is a synthetic negative of the given size.
pub(crate) fn add_frame(
    library: &Library,
    roll: RollId,
    index: u32,
    width: u32,
    height: u32,
) -> FrameId {
    add_frame_with(library, roll, index, width, height, Pattern::default())
}

/// [`add_frame`] with a chosen picture (the default one is a smooth gradient).
pub(crate) fn add_frame_with(
    library: &Library,
    roll: RollId,
    index: u32,
    width: u32,
    height: u32,
    pattern: Pattern,
) -> FrameId {
    let params = Params {
        width,
        height,
        rebate: [width / 14; 4],
        pattern,
        ..Params::default()
    };
    add_frame_params(library, roll, index, &params)
}

/// A frame whose original is the synthetic negative of `params`, with its infrared plane (as a
/// file of its own, like the LS-50 import makes) when the parameters ask for one.
pub(crate) fn add_frame_params(
    library: &Library,
    roll: RollId,
    index: u32,
    params: &Params,
) -> FrameId {
    add_frame_inner(library, roll, index, params, None)
}

/// [`add_frame_params`] for a frame the way an import stores it: with a starting recipe, and not
/// marked edited. The catalog gives it the next index in the roll.
pub(crate) fn add_imported_frame(
    library: &Library,
    roll: RollId,
    params: &Params,
    recipe: &Recipe,
) -> FrameId {
    add_frame_inner(library, roll, 0, params, Some(recipe))
}

fn add_frame_inner(
    library: &Library,
    roll: RollId,
    index: u32,
    params: &Params,
    recipe: Option<&Recipe>,
) -> FrameId {
    let (width, height) = (params.width, params.height);
    let scan = synthetic::negative(u64::from(index), params).unwrap();
    let id = FrameId::new();
    let rel = originals_rel(roll, id).join("scan.tif");
    let path = library.resolve(&rel).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    write_tiff16(&path, &from_f32_linear(&scan.image), Compression::None).unwrap();
    let ir_rel = originals_rel(roll, id).join("ir.tif");
    if let Some(ir) = &scan.ir {
        let ir_path = library.resolve(&ir_rel).unwrap();
        write_tiff16(&ir_path, &from_f32_linear(ir), Compression::None).unwrap();
    }
    let frame = Frame {
        id,
        roll_id: roll,
        index_in_roll: index,
        kind: FrameKind::ScanRgbIr,
        width,
        height,
        has_ir: scan.ir.is_some(),
        note: String::new(),
        flag: gtp_core::FrameFlag::None,
        created_at: String::new(),
        edited_at: None,
    };
    let mut sources = vec![SourceFile {
        frame_id: id,
        role: SourceRole::Rgb,
        rel_path: rel.to_string_lossy().replace('\\', "/"),
        sha256: String::new(),
        bytes: 0,
    }];
    if scan.ir.is_some() {
        sources.push(SourceFile {
            frame_id: id,
            role: SourceRole::Ir,
            rel_path: ir_rel.to_string_lossy().replace('\\', "/"),
            sha256: String::new(),
            bytes: 0,
        });
    }
    library
        .write(|c| match recipe {
            Some(recipe) => c
                .insert_imported_frame(&frame, &sources, recipe)
                .map(|_| ()),
            None => {
                c.insert_frame(&frame)?;
                for source in &sources {
                    c.insert_source(source)?;
                }
                Ok(())
            }
        })
        .unwrap();
    id
}

impl Fixture {
    pub(crate) fn new(label: &str) -> Self {
        let temp = TempDir::new(&format!("develop-{label}"));
        let dir = temp.path().to_owned();
        let library = Arc::new(Library::create(&dir, "Develop").unwrap());
        let roll = roll_create(
            &library,
            RollInput {
                name: "Roll".into(),
                ..RollInput::default()
            },
        )
        .unwrap()
        .id;
        Self {
            dir,
            library,
            roll,
            service: Arc::new(DevelopService::default()),
            _temp: temp,
        }
    }

    /// A frame whose original is a synthetic negative of the given size.
    pub(crate) fn frame(&self, index: u32, width: u32, height: u32) -> FrameId {
        add_frame(&self.library, self.roll, index, width, height)
    }

    /// A frame whose picture is `pattern` (steps, blobs, ...), for tests that need edges.
    pub(crate) fn frame_with(
        &self,
        index: u32,
        width: u32,
        height: u32,
        pattern: Pattern,
    ) -> FrameId {
        add_frame_with(&self.library, self.roll, index, width, height, pattern)
    }

    /// A frame whose original and infrared plane are the synthetic negative of `params`.
    pub(crate) fn frame_params(&self, index: u32, params: &Params) -> FrameId {
        add_frame_params(&self.library, self.roll, index, params)
    }

    /// A frame as an import stores it (see [`add_imported_frame`]): with `recipe`, not edited.
    pub(crate) fn imported(&self, params: &Params, recipe: &Recipe) -> FrameId {
        add_imported_frame(&self.library, self.roll, params, recipe)
    }

    /// A frame with no original file, enough for saving and copying recipes.
    pub(crate) fn bare(&self, index: u32) -> FrameId {
        let id = FrameId::new();
        self.library
            .write(|c| {
                c.insert_frame(&Frame {
                    id,
                    roll_id: self.roll,
                    index_in_roll: index,
                    kind: FrameKind::ScanRgbIr,
                    width: 10,
                    height: 10,
                    has_ir: false,
                    note: String::new(),
                    flag: gtp_core::FrameFlag::None,
                    created_at: String::new(),
                    edited_at: None,
                })
            })
            .unwrap();
        id
    }

    pub(crate) fn stored(&self, frame: FrameId) -> Option<Recipe> {
        self.library.read(|c| c.load_recipe(frame)).unwrap()
    }

    pub(crate) fn edited(&self, frame: FrameId) -> bool {
        self.library
            .read(|c| c.get_frame(frame))
            .unwrap()
            .edited_at
            .is_some()
    }
}
