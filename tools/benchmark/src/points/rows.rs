//! The rows of the report: what each one's points are, in the order of the tables. The candidates
//! for the app are fixed here, R1 to R7; each uses only the picture, its roll and the film base.

pub const BEST: usize = 0;
/// Today's points with their learned shift and scale: the "today" of the pass mark.
pub const TODAY: usize = 1;
pub const R1: usize = 2;
pub const R2: usize = 3;
pub const R3: usize = 4;
pub const R4: usize = 5;
pub const R5: usize = 6;
pub const R6: usize = 7;
pub const R7: usize = 8;
/// R1 and R6 learned on training frames of the frame's own development process.
pub const R1_TOLD: usize = 9;
pub const R6_TOLD: usize = 10;
/// R6 with searched constants in place of Nikon Scan's proportions.
pub const R6_SEARCHED: usize = 11;
/// The rows built on percentiles without the shift and scale.
pub const TODAY_UNSCALED: usize = 12;
pub const R3_UNSCALED: usize = 13;
pub const R4_UNSCALED: usize = 14;
pub const PICTURE_UNSCALED: usize = 15;
pub const R3_PICTURE_UNSCALED: usize = 16;
pub const R4_PICTURE_UNSCALED: usize = 17;
pub const ROWS: usize = 18;

/// The rows that are candidates for the app.
pub const CANDIDATES: [usize; 7] = [R1, R2, R3, R4, R5, R6, R7];
/// The candidates added after the data was first seen, marked `*` in the tables.
pub const ADDED_LATE: [usize; 3] = [R5, R6, R7];

pub const ROW_NAMES: [&str; ROWS] = [
    "best points (ceiling)",
    "today's, scaled",
    "R1 film base",
    "R2 neutral greys",
    "R3 blend",
    "R4 roll",
    "R5 picture levels *",
    "R6 steadier ratios *",
    "R7 roll levels *",
    "R1 told the process",
    "R6 told the process",
    "R6 searched constants",
    "today's, unscaled",
    "R3 blend, unscaled",
    "R4 roll, unscaled",
    "picture, unscaled",
    "R3 on picture, unscaled",
    "R4 on picture, unscaled",
];

/// Short heads for the per-frame tables, in the rows' order.
pub const SHORT_NAMES: [&str; ROWS] = [
    "best", "today", "R1", "R2", "R3", "R4", "R5*", "R6*", "R7*", "R1told", "R6told", "R6srch",
    "today-u", "R3-u", "R4-u", "pic-u", "R3p-u", "R4p-u",
];

/// What the `*` of a row's name means.
pub const LATE_NOTE: &str = "* added after the first run.";
