//! Needs a real Scanlight V4 on USB, so it is ignored. Run it on the Mac with
//! `cargo test -p gtp-capture --test scanlight_hardware -- --ignored --test-threads=1` (the tests
//! share one light, so they run one after the other). Optional:
//! `GTP_SCANLIGHT_PORT=/dev/cu.usbmodem1101`. The red LED lights at a low level for half a
//! second. Proven on macOS only; on the author's Windows PC it fails with "did not answer".

use std::time::{Duration, Instant};

use gtp_capture::scanlight::port::{probe, LightPort, SerialLightPort, PROBE_TIMEOUT};
use gtp_capture::scanlight::protocol::{all_off, set_color};
use gtp_capture::{LightSource, ScanlightV4};

#[test]
#[ignore = "needs a real Scanlight V4"]
fn a_real_light_answers_reports_readings_and_switches_off() {
    let port = std::env::var("GTP_SCANLIGHT_PORT").ok();
    let mut light = ScanlightV4::new();
    let info = light.connect(port.as_deref()).unwrap();
    assert!(info.recognised, "unexpected hardware ID: {info:?}");

    let until = Instant::now() + Duration::from_secs(3);
    while light.status().temp_c.is_none() || light.status().vbus_mv.is_none() {
        assert!(Instant::now() < until, "no LED_TEMP and VBUS within 3 s");
        std::thread::sleep(Duration::from_millis(50));
    }
    let status = light.status();
    assert!(status.connected);
    assert!(status.vbus_mv.is_some_and(|mv| (4000..6000).contains(&mv)));

    light.set_levels([16, 0, 0]).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    light.set_levels([0, 0, 0]).unwrap();
}

/// Switches the light off when dropped, so a failed test does not leave it on.
struct OffAtEnd(Box<dyn LightPort>);

impl Drop for OffAtEnd {
    fn drop(&mut self) {
        let _ = self.0.write_all(&all_off());
    }
}

/// How long a change of colour takes (spec section 11: at most 50 ms). The light does not
/// acknowledge a colour, so each change is followed at once by a request for the version: commands
/// are read in order, so the answer shows that the colour was handled before it. The LEDs'
/// own rise time is not in the figure. Prints the median and the worst of 60 changes; add
/// `--nocapture` to see them.
#[test]
#[ignore = "needs a real Scanlight V4"]
#[allow(clippy::print_stdout)]
fn time_a_colour_switch() {
    let name = match std::env::var("GTP_SCANLIGHT_PORT") {
        Ok(name) => name,
        Err(_) => ScanlightV4::new().connect(None).unwrap().port,
    };
    let mut light = OffAtEnd(Box::new(SerialLightPort::open(&name).unwrap()));
    // The first answer also waits for the port to wake up, so it is not counted.
    probe(light.0.as_mut(), PROBE_TIMEOUT).unwrap();

    let mut times: Vec<Duration> = (0..60)
        .map(|i| {
            let mut colour = [0, 0, 0];
            colour[i % 3] = 16;
            let started = Instant::now();
            light.0.write_all(&set_color(colour)).unwrap();
            probe(light.0.as_mut(), PROBE_TIMEOUT).unwrap();
            let took = started.elapsed();
            std::thread::sleep(Duration::from_millis(50));
            took
        })
        .collect();
    times.sort();
    println!(
        "colour switch: median {:.1} ms, worst {:.1} ms (limit 50 ms)",
        times[times.len() / 2].as_secs_f64() * 1000.0,
        times[times.len() - 1].as_secs_f64() * 1000.0
    );
}
