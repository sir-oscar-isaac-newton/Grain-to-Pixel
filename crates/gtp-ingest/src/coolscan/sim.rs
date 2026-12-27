//! A simulated scanner behind the traits of [`super::unit`]. It writes down every call and every
//! pass that ran to its end, and a test can make any of them fail, hang, panic or set a cancel.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard};

use super::unit::{
    Area, Arrived, Bus, Exposure, Fault, Listing, PassKind, Picture, Roll, Scanned, Settings, Unit,
};
use crate::scanner::CancelToken;

pub(super) const DEVICE: &str = "usb:1-2";
/// How long a found frame is along the film.
pub(super) const LENGTH: u32 = 6000;
/// Where the first frame of the simulated roll starts, and how far apart the frames are.
pub(super) const FIRST_TOP: u32 = 1000;
pub(super) const PITCH: u32 = 6200;
/// How many columns of the thumbnail each frame has, the address of the first column of the
/// thumbnail and the addresses from one column to the next.
pub(super) const COLUMNS: usize = 4;
pub(super) const FIRST_COLUMN: u32 = 960;
pub(super) const COLUMN_STEP: u32 = 1550;

/// A place in a job where something can happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Point {
    Open,
    Film,
    Load,
    Stage,
    Resume,
    /// While the thumbnail arrives.
    Discover,
    Perforations,
    /// Before any picture data of a frame.
    Focus,
    /// Metering data is arriving.
    Metering,
    /// All metering data is in.
    Metered,
    /// Scan data is arriving.
    Scanning,
    /// All scan data is in.
    Scanned,
    Eject,
    Close,
    List,
}

pub(super) enum Act {
    Fail(Fault),
    /// Blocks until the other end sends or is dropped.
    Stall(Receiver<()>),
    Cancel(CancelToken),
    Panic,
}

/// The simulated scanner and its film.
pub(super) struct State {
    pub units: Vec<Listing>,
    pub loaded: bool,
    /// Whether `load` brings the film in.
    pub loadable: bool,
    /// Which film is in; kept frames resume only on the same one.
    pub film: u8,
    pub frames: usize,
    pub readings: Vec<u32>,
    pub end: u32,
    pub gives_ir: bool,
    pub blocks: usize,
    pub supported: bool,
    pub ejects: bool,
    /// Whether the roll comes with its thumbnail.
    pub thumbnail: bool,
    /// The addresses of the thumbnail's columns: how many more there are than the thumbnail is
    /// wide (fewer if negative), or `None` for none at all.
    pub addresses: Option<isize>,
    pub first_column: u32,
    pub column_step: u32,
    /// Whether a measurement can be kept to use again.
    pub keeps: bool,
    /// Every call, in order.
    pub log: Vec<String>,
    /// The rectangle of each finished scan, and the exposure it was given.
    pub scans: Vec<(Area, Option<Exposure>)>,
    /// The settings of each finished scan.
    pub settings: Vec<Settings>,
    rules: Vec<(Point, usize, Act)>,
    seen: HashMap<Point, usize>,
    meterings: u32,
}

#[derive(Clone)]
pub(super) struct Sim(Arc<Mutex<State>>);

pub(super) fn found(index: usize) -> Area {
    let top = FIRST_TOP + PITCH * index as u32;
    Area {
        top,
        left: 0,
        bottom: top + LENGTH,
        right: 3946,
    }
}

impl Sim {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            units: vec![Listing {
                id: DEVICE.into(),
                name: "Nikon LS-50 ED".into(),
                held: false,
            }],
            loaded: true,
            loadable: false,
            film: 1,
            frames: 6,
            readings: vec![900, 500, 1_500],
            end: 60_000,
            gives_ir: true,
            blocks: 8,
            supported: true,
            ejects: true,
            thumbnail: true,
            addresses: Some(0),
            first_column: FIRST_COLUMN,
            column_step: COLUMN_STEP,
            keeps: true,
            log: Vec::new(),
            scans: Vec::new(),
            settings: Vec::new(),
            rules: Vec::new(),
            seen: HashMap::new(),
            meterings: 0,
        })))
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Makes `act` happen the `nth` time (from 1) the job passes `point`.
    pub fn on(&self, point: Point, nth: usize, act: Act) {
        self.state().rules.push((point, nth, act));
    }

    /// How often a job has passed `point`.
    pub fn passed(&self, point: Point) -> usize {
        self.state().seen.get(&point).copied().unwrap_or(0)
    }

    /// How many calls in the log start with `prefix`.
    pub fn count(&self, prefix: &str) -> usize {
        self.state()
            .log
            .iter()
            .filter(|line| line.starts_with(prefix))
            .count()
    }

    fn note(&self, line: impl Into<String>) {
        self.state().log.push(line.into());
    }

    fn at(&self, point: Point) -> Result<(), Fault> {
        let act = {
            let mut state = self.state();
            let seen = state.seen.entry(point).or_insert(0);
            *seen += 1;
            let seen = *seen;
            let rule = state
                .rules
                .iter()
                .position(|(p, nth, _)| *p == point && *nth == seen);
            rule.map(|i| state.rules.remove(i).2)
        };
        // The state is not locked while the act runs, so a stalled unit can still be looked at
        match act {
            None => Ok(()),
            Some(Act::Fail(fault)) => Err(fault),
            Some(Act::Stall(release)) => {
                let _ = release.recv();
                Ok(())
            }
            Some(Act::Cancel(token)) => {
                token.cancel();
                Ok(())
            }
            Some(Act::Panic) => panic!("the simulated scanner code fails"),
        }
    }

    fn roll(&self, kept: Option<Vec<u8>>) -> Roll {
        let state = self.state();
        let width = state.frames * COLUMNS;
        let column_addresses = state.addresses.map(|more| {
            (0..width.saturating_add_signed(more) as u32)
                .map(|column| state.first_column + state.column_step * column)
                .collect()
        });
        Roll {
            frames: (0..state.frames).map(found).collect(),
            strip: state.thumbnail.then(|| Picture {
                width: width as u32,
                height: 1,
                // Each value is its own, so a test sees the order
                rgb16: (0..width as u16 * 3).collect(),
                ir16: None,
            }),
            column_addresses,
            kept,
        }
    }
}

impl Bus for Sim {
    fn list(&self) -> Vec<Listing> {
        self.note("list");
        let _ = self.at(Point::List);
        self.state().units.clone()
    }

    fn open(&self, id: &str) -> Result<Box<dyn Unit>, Fault> {
        self.note(format!("open {id}"));
        self.at(Point::Open)?;
        Ok(Box::new(SimUnit(self.clone())))
    }
}

struct SimUnit(Sim);

impl SimUnit {
    /// Half of a pass, whatever happens in the middle of it, then the rest.
    fn pass(
        &self,
        pass: PassKind,
        during: Point,
        after: Point,
        on: &mut dyn FnMut(Arrived) -> ControlFlow<()>,
    ) -> Result<(), Fault> {
        let mut arrive = |done| match on(Arrived {
            pass,
            done,
            total: 100,
        }) {
            ControlFlow::Break(()) => Err(Fault::Cancelled),
            ControlFlow::Continue(()) => Ok(()),
        };
        arrive(50)?;
        self.0.at(during)?;
        arrive(100)?;
        // Written only where the progress callback let the last of the data through
        self.0.note(match pass {
            PassKind::Metering(_) => "ran metering",
            PassKind::Scan => "ran scanning",
        });
        self.0.at(after)
    }
}

impl Unit for SimUnit {
    fn refresh(&mut self) -> Result<(), Fault> {
        self.0.note("refresh");
        Ok(())
    }

    fn media_loaded(&mut self) -> Result<bool, Fault> {
        self.0.at(Point::Film)?;
        Ok(self.0.state().loaded)
    }

    fn load(&mut self) -> Result<bool, Fault> {
        self.0.note("load");
        self.0.at(Point::Load)?;
        let mut state = self.0.state();
        state.loaded |= state.loadable;
        Ok(state.loadable)
    }

    fn stage(&mut self) -> Result<(), Fault> {
        self.0.note("stage");
        self.0.at(Point::Stage)
    }

    fn check_settings(&mut self, _: &Settings) -> Result<(), Fault> {
        match self.0.state().supported {
            true => Ok(()),
            false => Err(Fault::Refused("multisampling is not supported".into())),
        }
    }

    fn resume(&mut self, kept: &[u8]) -> Result<Option<Roll>, Fault> {
        self.0.note("resume");
        self.0.at(Point::Resume)?;
        let same = kept == [self.0.state().film];
        Ok(same.then(|| self.0.roll(None)))
    }

    fn discover(&mut self, on: &mut dyn FnMut() -> ControlFlow<()>) -> Result<Roll, Fault> {
        self.0.note("discover");
        let mut arrive = || match on() {
            ControlFlow::Break(()) => Err(Fault::Cancelled),
            ControlFlow::Continue(()) => Ok(()),
        };
        arrive()?;
        self.0.at(Point::Discover)?;
        arrive()?;
        self.0.note("ran discovery");
        let kept = {
            let state = self.0.state();
            state.keeps.then(|| vec![state.film])
        };
        Ok(self.0.roll(kept))
    }

    fn perforations(&mut self) -> Result<Vec<u32>, Fault> {
        self.0.note("perforations");
        self.0.at(Point::Perforations)?;
        Ok(self.0.state().readings.clone())
    }

    fn film_end(&self) -> u32 {
        self.0.state().end
    }

    fn scan(
        &mut self,
        area: Area,
        settings: &Settings,
        exposure: Option<&Exposure>,
        on: &mut dyn FnMut(Arrived) -> ControlFlow<()>,
    ) -> Result<Scanned, Fault> {
        self.0.note(format!("focus {}", area.top));
        self.0.at(Point::Focus)?;
        let used = match exposure {
            Some(exposure) => exposure.clone(),
            None => {
                let meterings = {
                    let mut state = self.0.state();
                    state.meterings += 1;
                    state.meterings
                };
                self.0.note("meter");
                self.pass(PassKind::Metering(1), Point::Metering, Point::Metered, on)?;
                Exposure(vec![(1, meterings)])
            }
        };
        self.pass(PassKind::Scan, Point::Scanning, Point::Scanned, on)?;
        let mut state = self.0.state();
        state.scans.push((area, exposure.cloned()));
        state.settings.push(*settings);
        let tone = (area.top / 100) as u16;
        Ok(Scanned {
            picture: Picture {
                width: 2,
                height: 1,
                rgb16: vec![tone; 6],
                ir16: (settings.ir && state.gives_ir).then(|| vec![tone + 1; 2]),
            },
            exposure: used,
            blocks: state.blocks,
        })
    }

    fn eject(&mut self) -> Result<bool, Fault> {
        self.0.note("eject");
        self.0.at(Point::Eject)?;
        Ok(self.0.state().ejects)
    }

    fn close(self: Box<Self>) -> Result<(), Fault> {
        self.0.note("close");
        self.0.at(Point::Close)
    }
}
