//! Negative-to-positive maths: film-base measurement, normalization, inversion, frame-area
//! detection, the unlit carrier and clear scanner light. Pure functions over `ImageF32` (docs/architecture.md section 3).

mod auto_base;
mod clear_light;
mod film_base;
mod frame_detect;
mod invert;
mod normalize;
mod unlit;

pub use auto_base::{auto_film_base, auto_film_base_lit};
pub use clear_light::clear_edges;
pub use film_base::{roll_base, sample_film_base, BaseEstimate, Rect};
pub use frame_detect::{
    detect_camera_frame, detect_frame, detect_frame_with, FrameDetection, FrameHint, BLACK_LEVEL,
    MIN_CONFIDENCE, REBATE_TOLERANCE,
};
pub use invert::{
    auto_levels, auto_levels_combined, combine_weights, invert, levels_from_sample, levels_or_auto,
    LevelPoint, DAYLIGHT_FADE_DENSITY, DAYLIGHT_SHIFT_AT_100, DEFAULT_HIGH_PERCENTILE,
    DEFAULT_LOW_PERCENTILE,
};
pub use normalize::{normalize, EPSILON};
pub use unlit::{holder_edges, unlit_edges, EdgeMask};
