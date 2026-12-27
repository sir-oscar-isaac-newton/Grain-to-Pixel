//! The traits of [`super::unit`] with the `nkscan` library, the one file that uses it (ADR 0032).
//! What is done around each call follows the library's own command line (`bin/nkscan/scan.rs` and
//! `io.rs` of 0.22.0), so that a scan is stored as before: as the film lies, not rotated, cut to the
//! columns that hold film.
//!
//! The library's calls are async but block natively; every one is waited for on the thread of the
//! job.

use std::io::ErrorKind;
use std::ops::ControlFlow;

use ::nkscan::device::{self, SelectError, Selector};
use ::nkscan::error::Error;
use ::nkscan::protocol::data::{PerforationInformation, Rect};
use ::nkscan::protocol::decode::{filled_columns, Samples};
use ::nkscan::protocol::sense::Intervention;
use ::nkscan::protocol::window::Channel;
use ::nkscan::scan::autoexpose::Exposures;
use ::nkscan::scan::cache;
use ::nkscan::scan::focus::Focus;
use ::nkscan::scan::frame::{self, Options, Phase};
use ::nkscan::scan::framing::{self, Discovery};
use ::nkscan::scan::meter::Metering;
use ::nkscan::scan::pass::Pass;
use ::nkscan::scan::profile::Film;
use ::nkscan::scan::window::Recipe;
use ::nkscan::session::Session;
use ::nkscan::transport;
use pollster::block_on;

use super::unit::{
    Area, Arrived, Bus, Exposure, Fault, Listing, PassKind, Picture, Roll, Scanned, Settings, Unit,
};

/// The app scans colour negatives.
const FILM: Film = Film::Negative;

/// The scanners the library finds.
pub(super) struct LibraryBus;

impl Bus for LibraryBus {
    fn list(&self) -> Vec<Listing> {
        block_on(device::list())
            .iter()
            .map(|found| Listing {
                id: found.attach.to_string(),
                name: found.name(),
                held: !found.opened,
            })
            .collect()
    }

    fn open(&self, id: &str) -> Result<Box<dyn Unit>, Fault> {
        block_on(async {
            let (_, transport) = Selector::Location(id.to_owned())
                .open()
                .await
                .map_err(select_fault)?;
            let session = Session::open(transport).await.map_err(fault)?;
            Ok(Box::new(LibraryUnit {
                session,
                samples: Samples::default(),
                base_density: None,
            }) as Box<dyn Unit>)
        })
    }
}

/// An open session, with what one call leaves for the next.
struct LibraryUnit {
    session: Session,
    /// The buffers of the last pass, kept so that each frame does not allocate them again.
    samples: Samples,
    /// The film base density off the thumbnail, which every frame is metered against.
    base_density: Option<[f64; 3]>,
}

impl LibraryUnit {
    fn recipe(&self, settings: &Settings) -> Recipe {
        let dpi = u16::try_from(settings.dpi).unwrap_or(u16::MAX);
        Recipe::new(
            self.session.capabilities(),
            Some(dpi),
            settings.samples,
            false,
            settings.ir,
        )
    }

    /// The roll of `discovery`, whose thumbnail is in `self.samples`.
    fn roll(&mut self, discovery: &Discovery, kept: Option<Vec<u8>>) -> Result<Roll, Fault> {
        self.base_density = discovery.base_density;
        let strip = match &discovery.thumbnail {
            Some(pass) => {
                // The pass of a frame comes stretched to 16 bits, the thumbnail does not
                self.samples.to_full_scale(pass.layout.sample_bits());
                Some(picture_of(&self.samples, pass, false)?)
            }
            None => None,
        };
        Ok(Roll {
            frames: discovery.frames.iter().copied().map(area).collect(),
            strip,
            column_addresses: discovery.column_addresses.clone(),
            kept,
        })
    }
}

impl Unit for LibraryUnit {
    fn refresh(&mut self) -> Result<(), Fault> {
        block_on(self.session.refresh()).map_err(fault)
    }

    fn media_loaded(&mut self) -> Result<bool, Fault> {
        block_on(self.session.media_loaded()).map_err(fault)
    }

    fn load(&mut self) -> Result<bool, Fault> {
        block_on(self.session.load()).map_err(fault)
    }

    fn stage(&mut self) -> Result<(), Fault> {
        block_on(self.session.stage()).map_err(fault)
    }

    fn check_settings(&mut self, settings: &Settings) -> Result<(), Fault> {
        self.recipe(settings)
            .supported(self.session.capabilities())
            .map_err(refusal)
    }

    fn resume(&mut self, kept: &[u8]) -> Result<Option<Roll>, Fault> {
        let resumed = block_on(cache::resume(
            &mut self.session,
            kept,
            FILM,
            None,
            &mut self.samples,
        ))
        .map_err(fault)?;
        resumed
            .map(|discovery| self.roll(&discovery, None))
            .transpose()
    }

    fn discover(&mut self, on: &mut dyn FnMut() -> ControlFlow<()>) -> Result<Roll, Fault> {
        let discovery = block_on(framing::discover_with(
            &mut self.session,
            None,
            FILM,
            &mut self.samples,
            |_| on(),
        ))
        .map_err(fault)?;
        // Without the bytes the next job measures the roll again, which is slower but not wrong
        let kept = discovery
            .to_bytes(self.session.capabilities(), FILM, None, &self.samples)
            .ok();
        self.roll(&discovery, kept)
    }

    fn perforations(&mut self) -> Result<Vec<u32>, Fault> {
        let read = block_on(self.session.read_perforations()).map_err(fault)?;
        let optical_dpi = self.session.capabilities().address.y_axis.optical_dpi;
        Ok(read
            .perfs
            .iter()
            .map(|reading| perforation_address(optical_dpi, reading))
            .collect())
    }

    fn film_end(&self) -> u32 {
        self.session
            .capabilities()
            .address
            .y_axis
            .address_range
            .last
    }

    fn scan(
        &mut self,
        area: Area,
        settings: &Settings,
        exposure: Option<&Exposure>,
        on: &mut dyn FnMut(Arrived) -> ControlFlow<()>,
    ) -> Result<Scanned, Fault> {
        let recipe = self.recipe(settings);
        let locked = exposure.map(exposures);
        let options = Options {
            exposures: locked.as_ref(),
            metering: Metering {
                base_density: self.base_density,
                ..Metering::new(FILM)
            },
            // Dust removal is the app's own (ADR 0032)
            clean: false,
            focus: Focus::default(),
        };
        let scanned = block_on(frame::scan_frame_with(
            &mut self.session,
            &recipe,
            rect(area),
            options,
            &mut self.samples,
            |phase, progress| {
                on(Arrived {
                    pass: match phase {
                        Phase::Meter(pass) => PassKind::Metering(pass),
                        Phase::Scan => PassKind::Scan,
                    },
                    done: progress.bytes,
                    total: progress.total,
                })
            },
        ))
        .map_err(fault)?;
        Ok(Scanned {
            picture: picture_of(&self.samples, &scanned.pass, settings.ir)?,
            exposure: exposure_of(&scanned.exposures),
            blocks: scanned.pass.blocks,
        })
    }

    fn eject(&mut self) -> Result<bool, Fault> {
        match block_on(self.session.eject()) {
            // An empty gate is what an eject is for
            Err(Error::Media(Intervention::NoMedium)) => Ok(true),
            other => other.map_err(refusal),
        }
    }

    fn close(self: Box<Self>) -> Result<(), Fault> {
        block_on(self.session.close()).map_err(fault)
    }
}

fn area(rect: Rect) -> Area {
    Area {
        top: rect.top,
        left: rect.left,
        bottom: rect.bottom,
        right: rect.right,
    }
}

fn rect(area: Area) -> Rect {
    Rect {
        top: area.top,
        left: area.left,
        bottom: area.bottom,
        right: area.right,
    }
}

fn exposure_of(exposures: &Exposures) -> Exposure {
    Exposure(
        exposures
            .iter()
            .map(|(channel, time)| (channel.id(), time))
            .collect(),
    )
}

fn exposures(exposure: &Exposure) -> Exposures {
    let mut exposures = Exposures::default();
    for &(channel, time) in &exposure.0 {
        exposures.set(Channel::from(channel), time);
    }
    exposures
}

fn picture_of(samples: &Samples, pass: &Pass, infrared: bool) -> Result<Picture, Fault> {
    let channels: Vec<u8> = pass.layout.colors().collect();
    picture(samples, &channels, pass.rows, pass.cols, infrared)
        .ok_or_else(|| Fault::Device(format!("a pass of channels {channels:?} is not a picture")))
}

/// Where red, green and blue are among the colour planes of a pass, which keep the order the unit
/// reads them in.
fn rgb_order(channels: &[u8]) -> Option<[usize; 3]> {
    let plane = |wanted| channels.iter().position(|&id| Channel::from(id) == wanted);
    Some([
        plane(Channel::Red)?,
        plane(Channel::Green)?,
        plane(Channel::Blue)?,
    ])
}

/// The planes of a pass of `rows` sensor pixels by `cols` lines along the film as one picture,
/// `cols` wide and `rows` high, without the lines at the end that the unit pads a pass with.
/// `None` if a colour is missing or a plane is short.
fn picture(
    samples: &Samples,
    channels: &[u8],
    rows: usize,
    cols: usize,
    infrared: bool,
) -> Option<Picture> {
    let order = rgb_order(channels)?;
    let size = rows * cols;
    let planes: Vec<&[u16]> = samples.colors.iter().map(Vec::as_slice).collect();
    if planes.len() != channels.len() || planes.iter().any(|plane| plane.len() < size) {
        return None;
    }
    let width = filled_columns(&planes, rows, cols);
    let pixels = || (0..rows).flat_map(move |y| (0..width).map(move |x| y * cols + x));
    let mut rgb16 = Vec::with_capacity(rows * width * 3);
    for at in pixels() {
        rgb16.extend(order.iter().map(|&plane| planes[plane][at]));
    }
    let ir16 = samples
        .ir
        .as_ref()
        .filter(|ir| infrared && ir.len() >= size)
        .map(|ir| pixels().map(|at| ir[at]).collect());
    Some(Picture {
        width: u32::try_from(width).ok()?,
        height: u32::try_from(rows).ok()?,
        rgb16,
        ir16,
    })
}

/// The address of a perforation reading. The library computes this for itself (`Spec::address` in
/// `scan/boundary/perforation/resample.rs` of 0.22.0) but does not offer it.
fn perforation_address(optical_dpi: u16, reading: &PerforationInformation) -> u32 {
    // Addresses from one perforation to the next, per fifth of it, and per encoder pulse
    let (pitch, phase, step) = match optical_dpi {
        4000 => (756, 154, 7),
        _ => (540, 110, 5),
    };
    let decimal = u32::from(reading.perf_decimal);
    let length = if decimal < 4 {
        phase
    } else {
        pitch - 4 * phase
    };
    u32::from(reading.perf_number) * pitch
        + decimal * phase
        + u32::from(reading.pulse_number).min(length - 1) * step
}

/// An error of the library in our terms, by its type.
fn fault(error: Error) -> Fault {
    let said = error.to_string();
    match error {
        Error::Transport(transport::Error::Timeout(_)) => Fault::Silent(said),
        Error::Transport(transport::Error::Io(io)) => match io.kind() {
            ErrorKind::TimedOut => Fault::Silent(said),
            // A reply that does not parse: the unit is there but says something else
            ErrorKind::InvalidData => Fault::Device(said),
            _ => Fault::Lost(said),
        },
        Error::Busy(_) => Fault::Busy(said),
        Error::Media(Intervention::NoMedium | Intervention::NothingToLoad) => Fault::NoFilm(said),
        Error::Media(_) => Fault::Media(said),
        Error::NotFound => Fault::NotFound(said),
        Error::Cancelled => Fault::Cancelled,
        // The library also says unsupported of a unit that misbehaves; see [`refusal`]
        Error::Unsupported { .. } | Error::Device(_) => Fault::Device(said),
    }
}

/// As [`fault`], for checking the settings and ejecting, where unsupported means that the unit does
/// not offer what was asked.
fn refusal(error: Error) -> Fault {
    match error {
        Error::Unsupported { .. } => Fault::Refused(error.to_string()),
        other => fault(other),
    }
}

/// As [`fault`], for opening the unit at a place on the bus.
fn select_fault(error: SelectError) -> Fault {
    match error {
        // The unit was found but its interface cannot be had: someone else has it
        SelectError::Open(Error::Transport(transport::Error::Io(io))) => {
            Fault::Held(io.to_string())
        }
        SelectError::Open(other) => fault(other),
        other @ (SelectError::NotFound | SelectError::Ambiguous(_)) => {
            Fault::NotFound(other.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::time::Duration;

    use ::nkscan::protocol::sense::{Contention, Fault as SenseFault, Refusal};

    use super::*;

    #[test]
    fn red_green_and_blue_are_found_by_channel_not_by_place() {
        assert_eq!(rgb_order(&[1, 2, 3]), Some([0, 1, 2]));
        assert_eq!(rgb_order(&[2, 3, 1]), Some([2, 0, 1]));
        assert_eq!(rgb_order(&[1, 2]), None, "no blue");
        assert_eq!(rgb_order(&[0]), None, "one channel is not colour");
    }

    /// Two sensor pixels by four lines along the film, the last line never read. The planes come in
    /// the order blue, red, green and say which channel, row and column each sample is.
    fn samples() -> Samples {
        let plane = |channel: u16| {
            (0..2)
                .flat_map(|y| {
                    (0..4).map(move |x| {
                        if x == 3 {
                            0
                        } else {
                            channel * 100 + y * 10 + x
                        }
                    })
                })
                .collect::<Vec<u16>>()
        };
        Samples {
            colors: vec![plane(3), plane(1), plane(2)],
            ir: Some(vec![900, 901, 902, 0, 910, 911, 912, 0]),
        }
    }

    #[test]
    fn a_picture_keeps_the_way_round_of_the_pass_and_drops_the_lines_without_film() {
        let picture = picture(&samples(), &[3, 1, 2], 2, 4, true).unwrap();
        assert_eq!((picture.width, picture.height), (3, 2));
        assert_eq!(
            picture.rgb16,
            [
                100, 200, 300, 101, 201, 301, 102, 202, 302, // the first sensor row
                110, 210, 310, 111, 211, 311, 112, 212, 312,
            ]
        );
        assert_eq!(picture.ir16, Some(vec![900, 901, 902, 910, 911, 912]));
    }

    #[test]
    fn infrared_is_given_only_when_asked_for_and_there() {
        let without = picture(&samples(), &[3, 1, 2], 2, 4, false).unwrap();
        assert_eq!(without.ir16, None);
        let mut none = samples();
        none.ir = None;
        assert_eq!(picture(&none, &[3, 1, 2], 2, 4, true).unwrap().ir16, None);
    }

    #[test]
    fn planes_that_do_not_make_a_picture_are_refused() {
        assert_eq!(picture(&samples(), &[3, 1, 2], 3, 4, false), None);
        assert_eq!(picture(&samples(), &[3, 1], 2, 4, false), None);
    }

    #[test]
    fn a_perforation_reading_has_the_address_the_library_gives_it() {
        let reading = |perf_number, perf_decimal, pulse_number| PerforationInformation {
            perf_number,
            count_switching_flag: false,
            perf_decimal,
            pulse_number,
        };
        assert_eq!(perforation_address(4000, &reading(0, 0, 0)), 0);
        assert_eq!(perforation_address(4000, &reading(2, 3, 5)), 2009);
        // The pulses cannot run into the next fifth, and the last fifth is shorter
        assert_eq!(perforation_address(4000, &reading(1, 0, 255)), 756 + 1071);
        assert_eq!(perforation_address(4000, &reading(1, 4, 255)), 1372 + 973);
        assert_eq!(perforation_address(2900, &reading(2, 3, 5)), 1435);
    }

    #[test]
    fn an_exposure_goes_through_our_type_unchanged() {
        let ours = Exposure(vec![(1, 50_842), (2, 60_000), (3, 71_125)]);
        assert_eq!(exposure_of(&exposures(&ours)), ours);
    }

    fn io_error(kind: ErrorKind) -> Error {
        Error::Transport(io::Error::from(kind).into())
    }

    #[test]
    fn errors_are_told_by_their_type() {
        let timeout = Error::Transport(transport::Error::Timeout(Duration::from_secs(1)));
        assert!(matches!(fault(timeout), Fault::Silent(_)));
        assert!(matches!(
            fault(io_error(ErrorKind::TimedOut)),
            Fault::Silent(_)
        ));
        assert!(matches!(
            fault(io_error(ErrorKind::NotConnected)),
            Fault::Lost(_)
        ));
        assert!(matches!(
            fault(io_error(ErrorKind::InvalidData)),
            Fault::Device(_)
        ));
        assert!(matches!(
            fault(Error::Busy(Contention::Busy)),
            Fault::Busy(_)
        ));
        assert!(matches!(
            fault(Error::Media(Intervention::NoMedium)),
            Fault::NoFilm(_)
        ));
        assert!(matches!(
            fault(Error::Media(Intervention::AdapterUnlocked)),
            Fault::Media(_)
        ));
        assert!(matches!(fault(Error::NotFound), Fault::NotFound(_)));
        assert_eq!(fault(Error::Cancelled), Fault::Cancelled);
        let rejected = SenseFault::Rejected(Refusal::BadCdbField, None);
        assert!(matches!(
            fault(Error::Device(Box::new(rejected))),
            Fault::Device(_)
        ));
    }

    #[test]
    fn unsupported_is_a_refusal_only_where_something_was_asked_for() {
        let unsupported = || Error::Unsupported {
            op: "multisampling",
            reason: String::new(),
        };
        let said = || "multisampling is not supported".to_owned();
        assert_eq!(fault(unsupported()), Fault::Device(said()));
        assert_eq!(refusal(unsupported()), Fault::Refused(said()));
        // Anything else is the same fault at every call
        assert!(matches!(
            refusal(Error::Busy(Contention::Busy)),
            Fault::Busy(_)
        ));
    }

    #[test]
    fn a_unit_that_cannot_be_claimed_is_held_and_a_missing_one_not_found() {
        assert!(matches!(
            select_fault(SelectError::Open(io_error(ErrorKind::PermissionDenied))),
            Fault::Held(_)
        ));
        assert!(matches!(
            select_fault(SelectError::NotFound),
            Fault::NotFound(_)
        ));
        assert!(matches!(
            select_fault(SelectError::Open(Error::NotFound)),
            Fault::NotFound(_)
        ));
    }
}
