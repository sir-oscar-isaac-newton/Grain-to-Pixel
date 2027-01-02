//! U-45: each Develop slider has a coloured track that shows what it changes. The fixture states what
//! moving each from its low to its high value does. Here the render pipeline is asked, on a small
//! artificial patch and through the recipe fields the UI writes; the app's test
//! `slider-tracks.test.tsx` asks the same of the ends of the tracks.

// An integration test: its helpers are test code too, which `allow-unwrap-in-tests` does not see.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;

use gtp_app::{render, PipelineInput, RenderTarget};
use gtp_core::{FrameKind, ImageF32, Recipe};
use gtp_edit::{oklch_to_rgb, rgb_to_oklab};
use serde::Deserialize;
use serde_json::{Map, Value};

/// The side of the patch in pixels; the first pixel, a corner, is measured (the vignette).
const SIDE: u32 = 8;
/// The least change of Oklab lightness that counts as brighter or darker.
const BRIGHTNESS_STEP: f32 = 0.02;
/// The most a lightness may change and still count as the same.
const SAME_BRIGHTNESS: f32 = 0.05;
/// The least change of Oklab chroma that counts as more colourful.
const COLOUR_STEP: f32 = 0.02;
/// The most a chroma may change and still count as the same.
const SAME_COLOUR: f32 = 0.01;
/// The least change of a channel's share that counts as a rise or a fall.
const SHARE_STEP: f32 = 0.01;

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    track: String,
    /// What else the recipe needs: JSON pointer to value.
    #[serde(default)]
    recipe: Map<String, Value>,
    /// The JSON pointer of the recipe field the slider writes.
    field: String,
    low: f64,
    high: f64,
    patch: Patch,
    brightness: Option<Change>,
    #[serde(default)]
    rises: Vec<Channel>,
    #[serde(default)]
    falls: Vec<Channel>,
    colourfulness: Option<Change>,
    hue: Option<Change>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Patch {
    Rgb([f32; 3]),
    Oklch([f32; 3]),
}

#[derive(Deserialize, Clone, Copy, Debug)]
#[serde(rename_all = "lowercase")]
enum Change {
    Up,
    Down,
    Same,
}

#[derive(Deserialize, Clone, Copy, Debug)]
#[serde(rename_all = "lowercase")]
enum Channel {
    R,
    G,
    B,
}

/// Sets the value at a JSON pointer, making the object member when the default recipe leaves it out.
fn set(recipe: &mut Value, pointer: &str, value: Value) {
    let (parent, key) = pointer.rsplit_once('/').unwrap();
    match recipe.pointer_mut(parent).unwrap() {
        Value::Object(map) => {
            map.insert(key.to_owned(), value);
        }
        Value::Array(list) => list[key.parse::<usize>().unwrap()] = value,
        other => panic!("{pointer}: {other} has no members"),
    }
}

fn recipe_of(case: &Case, value: f64) -> Recipe {
    let mut json = serde_json::to_value(Recipe::default()).unwrap();
    for (pointer, given) in &case.recipe {
        set(&mut json, pointer, given.clone());
    }
    set(&mut json, &case.field, Value::from(value));
    let recipe: Recipe = serde_json::from_value(json).unwrap();
    // An unknown field is ignored on loading: a pointer with a typo would change nothing.
    if value != 0.0 {
        let written = serde_json::to_value(&recipe).unwrap();
        let read = written.pointer(&case.field).and_then(Value::as_f64);
        assert!(
            read.is_some_and(|read| (read - value).abs() < 1e-4),
            "{}: the recipe has no field {}",
            case.track,
            case.field
        );
    }
    recipe
}

/// The patch as the pipeline renders it with the slider at `value`: linear Rec.2020.
fn rendered(case: &Case, value: f64) -> [f32; 3] {
    let positive = match case.patch {
        Patch::Rgb(rgb) => rgb,
        Patch::Oklch(lch) => oklch_to_rgb(lch),
    };
    // With the default base and points the positive is the density of the scan.
    let scan = positive.map(|p| 10f32.powf(-p));
    let data = (0..SIDE * SIDE).flat_map(|_| scan).collect();
    let input = PipelineInput {
        rgb: Arc::new(ImageF32::new(SIDE, SIDE, 3, data).unwrap()),
        ir: None,
        film_base: None,
        film_base_trusted: false,
        light: None,
        full_long_edge: None,
        kind: FrameKind::ScanRgbIr,
    };
    let out = render(&input, &recipe_of(case, value), RenderTarget::Full).unwrap();
    [out.data[0], out.data[1], out.data[2]]
}

fn holds(change: Change, delta: f32, step: f32, same: f32) -> bool {
    match change {
        Change::Up => delta > step,
        Change::Down => delta < -step,
        Change::Same => delta.abs() < same,
    }
}

fn share(rgb: [f32; 3], channel: Channel) -> f32 {
    rgb[channel as usize] / rgb.iter().sum::<f32>().max(f32::MIN_POSITIVE)
}

/// What of the case's claims the pipeline does not do.
fn faults(case: &Case) -> Vec<String> {
    let (low, high) = (rendered(case, case.low), rendered(case, case.high));
    let ([l0, a0, b0], [l1, a1, b1]) = (rgb_to_oklab(low), rgb_to_oklab(high));
    let mut faults = Vec::new();
    let mut check = |ok: bool, what: String| {
        if !ok {
            faults.push(format!("{}: {what}, from {low:?} to {high:?}", case.track));
        }
    };
    if let Some(change) = case.brightness {
        let ok = holds(change, l1 - l0, BRIGHTNESS_STEP, SAME_BRIGHTNESS);
        check(ok, format!("brightness is not {change:?}"));
    }
    if let Some(change) = case.colourfulness {
        let delta = a1.hypot(b1) - a0.hypot(b0);
        let ok = holds(change, delta, COLOUR_STEP, SAME_COLOUR);
        check(ok, format!("colourfulness is not {change:?}"));
    }
    if let Some(change) = case.hue {
        let turn = (b1.atan2(a1) - b0.atan2(a0)).to_degrees().rem_euclid(360.0);
        let up = turn > 5.0 && turn < 180.0;
        check(
            matches!(change, Change::Up) && up,
            format!("the hue turns by {turn}"),
        );
    }
    for &channel in &case.rises {
        let ok = share(high, channel) - share(low, channel) > SHARE_STEP;
        check(ok, format!("{channel:?} does not rise"));
    }
    for &channel in &case.falls {
        let ok = share(low, channel) - share(high, channel) > SHARE_STEP;
        check(ok, format!("{channel:?} does not fall"));
    }
    faults
}

#[test]
fn every_slider_with_a_track_does_what_the_fixture_says() {
    let fixture: Fixture =
        serde_json::from_str(include_str!("fixtures/slider-tracks.json")).unwrap();
    assert!(!fixture.cases.is_empty());
    let wrong: Vec<String> = fixture.cases.iter().flat_map(faults).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
