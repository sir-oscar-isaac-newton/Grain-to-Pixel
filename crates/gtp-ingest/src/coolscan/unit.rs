//! What the adapter needs from a scanner, in plain data of our own: a [`Bus`] lists and opens units,
//! a [`Unit`] drives one that is open. `library.rs` implements them with the driver library and the
//! tests with a simulated scanner, so everything above runs without hardware.
//!
//! Positions are scanner addresses, 4000 per inch on the LS-50: `top` and `bottom` along the film,
//! `left` and `right` across it.

use std::ops::ControlFlow;

/// Why a call on a unit failed. The text is what the library said, for the details of an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Fault {
    /// A progress callback asked to stop.
    Cancelled,
    NotFound(String),
    /// Another driver or program has the unit.
    Held(String),
    Busy(String),
    NoFilm(String),
    /// The film or its adapter needs a person.
    Media(String),
    /// The connection is gone.
    Lost(String),
    /// A command got no answer in its time.
    Silent(String),
    /// The unit does not offer what was asked.
    Refused(String),
    /// Anything the unit reports as wrong with itself.
    Device(String),
}

/// A unit seen on the bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Listing {
    pub id: String,
    pub name: String,
    /// Another driver or program has it, so it cannot be used.
    pub held: bool,
}

/// The rectangle of a frame on the film.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Area {
    pub top: u32,
    pub left: u32,
    pub bottom: u32,
    pub right: u32,
}

/// A picture as the app stores it: 16-bit, row-major, red, green and blue interleaved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgb16: Vec<u16>,
    pub ir16: Option<Vec<u16>>,
}

/// What measuring the roll gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Roll {
    /// The frames in the order of the roll.
    pub frames: Vec<Area>,
    /// The framing thumbnail, where the unit takes one.
    pub strip: Option<Picture>,
    /// The address along the film of each column of the thumbnail, where the unit knows them. There
    /// can be more than the strip is wide, as empty columns at its end are cut off.
    pub column_addresses: Option<Vec<u32>>,
    /// What [`Unit::resume`] needs to use these frames again; `None` where they were resumed.
    pub kept: Option<Vec<u8>>,
}

/// The settings of a scan pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Settings {
    pub dpi: u32,
    pub samples: u8,
    pub ir: bool,
}

/// The exposure of each channel, as metered: channel identifier and time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Exposure(pub Vec<(u8, u32)>);

/// One scanned frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Scanned {
    pub picture: Picture,
    /// What it was exposed at, to use again for the next frame.
    pub exposure: Exposure,
    /// How much of the pass arrived; 0 is a black picture that no film made.
    pub blocks: usize,
}

/// Which pass picture data belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PassKind {
    /// A metering pass, counted from 1.
    Metering(usize),
    Scan,
}

/// How much of a pass has arrived. `total` is an estimate that the data can fall short of or pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Arrived {
    pub pass: PassKind,
    pub done: u64,
    pub total: u64,
}

/// The scanners that are attached.
pub(super) trait Bus: Send + Sync {
    /// The units attached, without opening a session on any.
    fn list(&self) -> Vec<Listing>;

    /// Opens a session on the unit `id`. Does not wait for film.
    fn open(&self, id: &str) -> Result<Box<dyn Unit>, Fault>;
}

/// An open scanner. Every call blocks until the unit has done it.
pub(super) trait Unit {
    /// Reads again what the unit says about itself and what is loaded.
    fn refresh(&mut self) -> Result<(), Fault>;

    fn media_loaded(&mut self) -> Result<bool, Fault>;

    /// Takes in what the adapter has waiting; `false` if it has nothing or cannot.
    fn load(&mut self) -> Result<bool, Fault>;

    /// Puts the unit in the state a scan expects. Moves the mechanism.
    fn stage(&mut self) -> Result<(), Fault>;

    /// `Refused` if the unit cannot scan with `settings`. Moves nothing.
    fn check_settings(&mut self, settings: &Settings) -> Result<(), Fault>;

    /// The frames measured earlier, if the film is still the one they were measured on.
    fn resume(&mut self, kept: &[u8]) -> Result<Option<Roll>, Fault>;

    /// Measures the roll. `on` is called as the thumbnail arrives and stops the pass with `Break`.
    fn discover(&mut self, on: &mut dyn FnMut() -> ControlFlow<()>) -> Result<Roll, Fault>;

    /// The addresses of the perforation readings of the roll.
    fn perforations(&mut self) -> Result<Vec<u32>, Fault>;

    /// The last address along the film that the unit reaches.
    fn film_end(&self) -> u32;

    /// Focuses on `area`, meters it unless `exposure` is given, and scans it. `on` is called as
    /// picture data arrives and stops the pass with `Break`.
    fn scan(
        &mut self,
        area: Area,
        settings: &Settings,
        exposure: Option<&Exposure>,
        on: &mut dyn FnMut(Arrived) -> ControlFlow<()>,
    ) -> Result<Scanned, Fault>;

    /// Gives the film back; `false` if this adapter cannot.
    fn eject(&mut self) -> Result<bool, Fault>;

    /// Releases the unit, so it can be opened again at once.
    fn close(self: Box<Self>) -> Result<(), Fault>;
}
