use serde::{Deserialize, Serialize};

use crate::error::{AppError, ErrorCode};
use crate::ids::RollId;
use crate::model::exposure::ExposureRatio;

/// Film format of a roll: 35 mm, or a medium-format frame on 120 film.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub enum FilmFormat {
    #[default]
    #[serde(rename = "35mm")]
    Mm35,
    #[serde(rename = "645")]
    Mf645,
    #[serde(rename = "6x6")]
    Mf6x6,
    #[serde(rename = "6x7")]
    Mf6x7,
    #[serde(rename = "6x9")]
    Mf6x9,
}

impl FilmFormat {
    /// The text stored in the catalog and written to the UI.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mm35 => "35mm",
            Self::Mf645 => "645",
            Self::Mf6x6 => "6x6",
            Self::Mf6x7 => "6x7",
            Self::Mf6x9 => "6x9",
        }
    }

    /// The format of stored text; `None` for text no version of the app wrote.
    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::Mm35,
            Self::Mf645,
            Self::Mf6x6,
            Self::Mf6x7,
            Self::Mf6x9,
        ]
        .into_iter()
        .find(|f| f.as_str() == text)
    }

    /// Long side over short side of one frame, from its nominal size in millimetres.
    pub fn aspect(self) -> f32 {
        match self {
            Self::Mm35 => 36.0 / 24.0,
            Self::Mf645 => 56.0 / 41.5,
            Self::Mf6x6 => 1.0,
            Self::Mf6x7 => 70.0 / 56.0,
            Self::Mf6x9 => 84.0 / 56.0,
        }
    }
}

/// What kind of film a roll is: colour negative, or black and white on a silver or a chromogenic
/// (C-41) emulsion. A frame of a black-and-white roll is inverted from one combined density, a
/// frame of a colour roll per channel (P-36, ADR 0017).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum FilmType {
    #[default]
    ColorNegative,
    BwSilver,
    BwChromogenic,
}

impl FilmType {
    /// True for black-and-white film of either kind: its frames are converted from one combined
    /// density (ADR 0017).
    pub fn is_black_and_white(self) -> bool {
        matches!(self, Self::BwSilver | Self::BwChromogenic)
    }

    /// The text stored in the catalog and written to the UI.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ColorNegative => "color_negative",
            Self::BwSilver => "bw_silver",
            Self::BwChromogenic => "bw_chromogenic",
        }
    }

    /// The film type of stored text; `None` for text no version of the app wrote.
    pub fn parse(text: &str) -> Option<Self> {
        [Self::ColorNegative, Self::BwSilver, Self::BwChromogenic]
            .into_iter()
            .find(|t| t.as_str() == text)
    }
}

/// The size of one frame of a roll on its captures, as fractions of the image. It places the window
/// that frame detection slides over a capture; each frame still finds its own position.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct FrameSize {
    pub w: f32,
    pub h: f32,
    /// How many measured frames this size averages; 0 when set by hand (a hand-set size is never
    /// replaced by a measurement).
    #[serde(default)]
    pub samples: u32,
}

impl FrameSize {
    /// A size is two fractions above 0 and at most 1.
    pub fn is_valid(&self) -> bool {
        [self.w, self.h]
            .iter()
            .all(|v| v.is_finite() && *v > 0.0 && *v <= 1.0)
    }

    /// The size averaged with one more measured frame; a hand-set size stays as it is.
    pub fn with_measurement(self, [w, h]: [f32; 2]) -> Self {
        if self.samples == 0 {
            return self;
        }
        let n = self.samples as f32;
        Self {
            w: (self.w * n + w) / (n + 1.0),
            h: (self.h * n + h) / (n + 1.0),
            samples: self.samples.saturating_add(1),
        }
    }
}

/// Highest ISO accepted for a roll (box or shot); beyond any film made.
pub const MAX_ISO: u32 = 102_400;

/// A roll of film: the unit that shares one measured film base. Its tags (in the catalog) count for
/// every frame on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Roll {
    pub id: RollId,
    pub name: String,
    pub film_stock: Option<String>,
    #[serde(default)]
    pub format: FilmFormat,
    /// Colour negative or black and white; colour negative until set.
    #[serde(default)]
    pub film_type: FilmType,
    /// The camera the roll was shot in.
    #[serde(default)]
    pub camera: Option<String>,
    /// The film's rated speed (box ISO).
    #[serde(default)]
    pub iso_box: Option<u32>,
    /// The speed it was exposed at; differs from `iso_box` when pushed or pulled.
    #[serde(default)]
    pub iso_shot: Option<u32>,
    /// When shooting started and ended: partial ISO dates (`2026`, `2026-07` or `2026-07-14`),
    /// checked by [`check_shot_range`].
    #[serde(default)]
    pub shot_from: Option<String>,
    #[serde(default)]
    pub shot_to: Option<String>,
    #[serde(default)]
    pub notes: String,
    /// Measured film base in linear scan values, shared by all frames of the roll.
    pub film_base_rgb: Option<[f32; 3]>,
    /// How sure the automatic measurement of `film_base_rgb` was (0 to 1). `None` when the base was
    /// set by hand, or there is no base yet.
    #[serde(default)]
    pub film_base_confidence: Option<f32>,
    /// The size of one frame on this roll's captures, for frame detection. `None` until measured
    /// or set; the format's aspect ratio stands in for it.
    #[serde(default)]
    pub frame_size: Option<FrameSize>,
    /// The roll has a flat field (the light of a bare-light triplet) that its camera-triplet frames are
    /// divided by when they are loaded; the field itself is kept apart (see `FlatField`).
    #[serde(default)]
    pub has_flat_field: bool,
    /// The aperture the flat field was shot at (H-24); `None` without a flat field or when its
    /// pictures did not say.
    #[serde(default)]
    pub flat_field_f_number: Option<ExposureRatio>,
    /// A colour balance an earlier version stored for the roll's scanner frames: the colour axes
    /// `[red_cyan, green_magenta, blue_yellow]` (P-22). Since P-48 nothing in the app writes or
    /// applies it (ADR 0035); a stored one stays in the library.
    /// The Develop view tells by it which frames still carry it, to clear it with new automatic levels.
    #[serde(default)]
    pub color_balance: Option<[f32; 3]>,
    /// RFC 3339 timestamp.
    pub created_at: String,
}

/// An automatic film base below this confidence is flagged, so the UI can ask for a manual pick
/// (the same threshold frame detection uses).
pub const FILM_BASE_MIN_CONFIDENCE: f32 = 0.5;

/// What storing a measured film base did to a roll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseChange {
    /// The roll keeps the base it had.
    Kept,
    /// The roll had no base; this one is now its base.
    Set,
    /// The roll had a low-confidence automatic base; this better one replaced it.
    Replaced,
}

impl Roll {
    /// True when the roll's film base was measured automatically with low confidence.
    pub fn film_base_uncertain(&self) -> bool {
        self.film_base_rgb.is_some()
            && self
                .film_base_confidence
                .is_some_and(|c| c < FILM_BASE_MIN_CONFIDENCE)
    }

    /// True when the roll has a film base that can be relied on: set by hand, or measured with a
    /// confidence of at least [`FILM_BASE_MIN_CONFIDENCE`].
    pub fn film_base_trusted(&self) -> bool {
        self.film_base_rgb.is_some() && !self.film_base_uncertain()
    }
}

fn invalid_date(text: &str) -> AppError {
    AppError::new(
        ErrorCode::InvalidInput,
        "Dates are written as 2026, 2026-07 or 2026-07-14.",
    )
    .with_details(text.to_owned())
}

/// A calendar day as `(year, month, day)`; tuples compare in date order.
type Ymd = (u32, u32, u32);

/// The first and last day covered by a partial ISO date.
fn date_bounds(text: &str) -> Result<(Ymd, Ymd), AppError> {
    let parts: Vec<&str> = text.split('-').collect();
    let number = |part: &str, len: usize| -> Result<u32, AppError> {
        if part.len() != len || !part.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid_date(text));
        }
        part.parse().map_err(|_| invalid_date(text))
    };
    let days_in = |year: u32, month: u32| match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    let year = number(parts.first().copied().unwrap_or(""), 4)?;
    if !(1800..=9999).contains(&year) {
        return Err(invalid_date(text));
    }
    match parts.len() {
        1 => Ok(((year, 1, 1), (year, 12, 31))),
        2 | 3 => {
            let month = number(parts[1], 2)?;
            if !(1..=12).contains(&month) {
                return Err(invalid_date(text));
            }
            if parts.len() == 2 {
                return Ok(((year, month, 1), (year, month, days_in(year, month))));
            }
            let day = number(parts[2], 2)?;
            if !(1..=days_in(year, month)).contains(&day) {
                return Err(invalid_date(text));
            }
            Ok(((year, month, day), (year, month, day)))
        }
        _ => Err(invalid_date(text)),
    }
}

/// The first and last day a partial date covers, as full ISO dates: `2026-07` is
/// `("2026-07-01", "2026-07-31")`. Full dates compare correctly as text.
pub fn partial_date_span(text: &str) -> Result<(String, String), AppError> {
    let (first, last) = date_bounds(text)?;
    let iso = |(y, m, d): Ymd| format!("{y:04}-{m:02}-{d:02}");
    Ok((iso(first), iso(last)))
}

/// Checks the shot dates of a roll: each is a valid partial date, and the range does not end before
/// it starts (`2026-07-14` to `2026-07` is fine: July ends after the 14th).
pub fn check_shot_range(from: Option<&str>, to: Option<&str>) -> Result<(), AppError> {
    let from = from.map(date_bounds).transpose()?;
    let to = to.map(date_bounds).transpose()?;
    if let (Some((start, _)), Some((_, end))) = (from, to) {
        if end < start {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "The roll's last shooting date is before its first.",
            ));
        }
    }
    Ok(())
}

/// Checks an ISO value (box or shot).
pub fn check_iso(iso: Option<u32>) -> Result<(), AppError> {
    match iso {
        Some(value) if !(1..=MAX_ISO).contains(&value) => Err(AppError::new(
            ErrorCode::InvalidInput,
            "That ISO is out of range.",
        )
        .with_details(value.to_string())),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_roll_round_trips_and_defaults_optional_fields() {
        let id = RollId::new();
        let json =
            format!(r#"{{"id":"{id}","name":"Roll 1","created_at":"2026-10-30T10:00:00Z"}}"#);
        let roll: Roll = serde_json::from_str(&json).unwrap();
        assert_eq!(roll.format, FilmFormat::Mm35);
        assert_eq!(roll.notes, "");
        assert!(roll.film_base_rgb.is_none() && roll.film_base_confidence.is_none());
        assert!(!roll.film_base_uncertain());
        assert!(roll.camera.is_none() && roll.iso_box.is_none() && roll.shot_from.is_none());

        let again: Roll = serde_json::from_str(&serde_json::to_string(&roll).unwrap()).unwrap();
        assert_eq!(again, roll);
    }

    #[test]
    fn the_format_is_written_as_35mm() {
        assert_eq!(
            serde_json::to_string(&FilmFormat::Mm35).unwrap(),
            "\"35mm\""
        );
    }

    #[test]
    fn every_format_has_its_text_and_aspect() {
        for (format, text, aspect) in [
            (FilmFormat::Mm35, "35mm", 1.5),
            (FilmFormat::Mf645, "645", 1.35),
            (FilmFormat::Mf6x6, "6x6", 1.0),
            (FilmFormat::Mf6x7, "6x7", 1.25),
            (FilmFormat::Mf6x9, "6x9", 1.5),
        ] {
            assert_eq!(format.as_str(), text);
            assert_eq!(FilmFormat::parse(text), Some(format));
            assert_eq!(
                serde_json::to_string(&format).unwrap(),
                format!("\"{text}\"")
            );
            assert!((format.aspect() - aspect).abs() < 0.02, "{text}");
        }
        assert_eq!(FilmFormat::parse("8x10"), None);
    }

    #[test]
    fn only_the_black_and_white_film_types_are_black_and_white() {
        assert!(!FilmType::ColorNegative.is_black_and_white());
        assert!(FilmType::BwSilver.is_black_and_white());
        assert!(FilmType::BwChromogenic.is_black_and_white());
    }

    #[test]
    fn every_film_type_has_its_text() {
        for (film_type, text) in [
            (FilmType::ColorNegative, "color_negative"),
            (FilmType::BwSilver, "bw_silver"),
            (FilmType::BwChromogenic, "bw_chromogenic"),
        ] {
            assert_eq!(film_type.as_str(), text);
            assert_eq!(FilmType::parse(text), Some(film_type));
            assert_eq!(
                serde_json::to_string(&film_type).unwrap(),
                format!("\"{text}\"")
            );
        }
        assert_eq!(FilmType::parse("slide"), None);
        assert_eq!(FilmType::default(), FilmType::ColorNegative);
    }

    #[test]
    fn a_roll_without_a_film_type_is_colour_negative() {
        let id = RollId::new();
        let json = format!(r#"{{"id":"{id}","name":"R","created_at":"x"}}"#);
        let roll: Roll = serde_json::from_str(&json).unwrap();
        assert_eq!(roll.film_type, FilmType::ColorNegative);
    }

    #[test]
    fn a_measured_frame_size_averages_and_a_hand_set_one_stays() {
        let size = FrameSize {
            w: 0.5,
            h: 0.8,
            samples: 1,
        };
        let next = size.with_measurement([0.52, 0.78]);
        assert_eq!(next.samples, 2);
        assert!((next.w - 0.51).abs() < 1e-6 && (next.h - 0.79).abs() < 1e-6);

        let by_hand = FrameSize { samples: 0, ..size };
        assert_eq!(by_hand.with_measurement([0.1, 0.1]), by_hand);

        assert!(size.is_valid());
        for bad in [(0.0, 0.5), (0.5, 1.2), (f32::NAN, 0.5), (-0.1, 0.5)] {
            let s = FrameSize {
                w: bad.0,
                h: bad.1,
                samples: 0,
            };
            assert!(!s.is_valid(), "{bad:?}");
        }
    }

    #[test]
    fn partial_dates_and_ranges_are_checked() {
        for ok in [
            (Some("2026"), None),
            (None, Some("2026-07")),
            (Some("2026-07-14"), Some("2026-07")),
            (Some("2026-07"), Some("2026-07-01")),
            (Some("2024-02-29"), Some("2025")),
        ] {
            assert!(check_shot_range(ok.0, ok.1).is_ok(), "{ok:?}");
        }
        for bad in [
            (Some("2026-7"), None),
            (Some("26"), None),
            (Some("2026-13"), None),
            (Some("2025-02-29"), None),
            (Some("2026-07-14-1"), None),
            (Some("2026/07"), None),
            (Some("2026-08"), Some("2026-07-31")),
            (Some("2027"), Some("2026")),
        ] {
            let err = check_shot_range(bad.0, bad.1).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput, "{bad:?}");
        }
    }

    #[test]
    fn only_a_low_confidence_automatic_base_is_uncertain() {
        let id = RollId::new();
        let json =
            format!(r#"{{"id":"{id}","name":"R","film_base_rgb":[0.8,0.5,0.3],"created_at":"x"}}"#);
        let mut roll: Roll = serde_json::from_str(&json).unwrap();
        assert!(
            !roll.film_base_uncertain(),
            "a base set by hand has no confidence"
        );
        roll.film_base_confidence = Some(0.3);
        assert!(roll.film_base_uncertain());
        roll.film_base_confidence = Some(FILM_BASE_MIN_CONFIDENCE);
        assert!(!roll.film_base_uncertain());
        roll.film_base_rgb = None;
        roll.film_base_confidence = Some(0.1);
        assert!(!roll.film_base_uncertain(), "no base, nothing to doubt");
    }

    #[test]
    fn a_base_is_trusted_when_it_is_set_by_hand_or_measured_with_confidence() {
        let id = RollId::new();
        let json = format!(r#"{{"id":"{id}","name":"R","created_at":"x"}}"#);
        let mut roll: Roll = serde_json::from_str(&json).unwrap();
        assert!(!roll.film_base_trusted(), "no base");
        roll.film_base_rgb = Some([0.8, 0.5, 0.3]);
        assert!(roll.film_base_trusted(), "set by hand");
        roll.film_base_confidence = Some(FILM_BASE_MIN_CONFIDENCE);
        assert!(roll.film_base_trusted());
        roll.film_base_confidence = Some(0.3);
        assert!(!roll.film_base_trusted(), "a guess");
    }

    #[test]
    fn a_partial_date_spans_its_first_and_last_day() {
        let span = |s: &str| partial_date_span(s).unwrap();
        assert_eq!(span("2026"), ("2026-01-01".into(), "2026-12-31".into()));
        assert_eq!(span("2026-07"), ("2026-07-01".into(), "2026-07-31".into()));
        assert_eq!(span("2024-02"), ("2024-02-01".into(), "2024-02-29".into()));
        assert_eq!(span("2025-02"), ("2025-02-01".into(), "2025-02-28".into()));
        assert_eq!(
            span("2026-07-14"),
            ("2026-07-14".into(), "2026-07-14".into())
        );
        for bad in ["", "2026-7", "2026-13", "2025-02-29", "July"] {
            assert!(partial_date_span(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn iso_must_be_positive_and_bounded() {
        assert!(check_iso(None).is_ok());
        assert!(check_iso(Some(400)).is_ok());
        assert!(check_iso(Some(0)).is_err());
        assert!(check_iso(Some(MAX_ISO + 1)).is_err());
    }
}
