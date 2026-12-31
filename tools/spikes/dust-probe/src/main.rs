//! dust-probe (R-09): the app's dust removal beside nkscan's, on stored scans. See README.md.

mod cleaners;
mod cmd_bench;
mod cmd_limits;
mod cmd_real;
mod cmd_sheet;
mod cmd_synth;
mod convert;
mod lab;
mod manifest;
mod metrics;
mod output;
mod outside;
mod prepare;
mod profile;
mod regions;
mod report;
mod rng;
mod scan;
mod spots;
mod synth;

use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "dust-probe <tune|report|real|synth|pick|sheet|bench|limits> [options]
  --scans all|tune|score|id,id   which scans of the manifest (default all)
  --out DIR                      where output goes (default probe-out beside Cargo.toml)
  --manifest FILE                the list of scans (default <out>/scans.json)
  --chosen T,G                   our chosen threshold and grow (default <out>/chosen.json)
  --seed N                       seed of the artificial dust (default 9)
  --at X,Y                       sheet: a place in scan pixels (may be repeated)";

struct Args {
    command: String,
    values: Vec<(String, String)>,
}

impl Args {
    fn parse() -> Result<Args> {
        let mut args = std::env::args().skip(1);
        let command = args.next().ok_or(USAGE)?;
        let mut values = Vec::new();
        while let Some(name) = args.next() {
            let name = name.strip_prefix("--").ok_or(USAGE)?.to_string();
            let value = args.next().ok_or(USAGE)?;
            values.push((name, value));
        }
        Ok(Args { command, values })
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

fn pair(text: &str) -> Result<(&str, &str)> {
    Ok(text
        .split_once(',')
        .ok_or("expected two values with a comma")?)
}

fn chosen(args: &Args, out: &Path) -> Result<(f32, u32)> {
    if let Some(text) = args.get("chosen") {
        let (t, g) = pair(text)?;
        return Ok((t.parse()?, g.parse()?));
    }
    let path = out.join("chosen.json");
    let text = std::fs::read_to_string(&path).map_err(|e| {
        format!(
            "{}: {e}; run tune and report first, or give --chosen",
            path.display()
        )
    })?;
    let value: serde_json::Value = serde_json::from_str(&text)?;
    let threshold = value["threshold"]
        .as_f64()
        .ok_or("chosen.json: threshold")?;
    let grow = value["grow"].as_u64().ok_or("chosen.json: grow")?;
    Ok((threshold as f32, u32::try_from(grow)?))
}

fn main() -> Result<()> {
    let args = Args::parse()?;
    let out = args.get("out").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("probe-out"),
        PathBuf::from,
    );
    if args.command == "bench-child" {
        let shape = args.get("shape").ok_or("--shape")?;
        let (w, rest) = pair(shape)?;
        let (h, turned) = pair(rest)?;
        let (t, g) = pair(args.get("tuned").ok_or("--tuned")?)?;
        return cmd_bench::child(
            args.get("cleaner").ok_or("--cleaner")?,
            Path::new(args.get("dir").ok_or("--dir")?),
            (w.parse()?, h.parse()?, turned == "1"),
            (t.parse()?, g.parse()?),
        );
    }
    std::fs::create_dir_all(&out)?;
    // The scans are private and read only: nothing is ever written among them.
    if std::fs::canonicalize(&out)?
        .components()
        .any(|c| c.as_os_str() == "samples")
    {
        return Err("the output folder must not be under samples".into());
    }
    if args.command == "report" {
        return report::report(&out);
    }
    let manifest = args
        .get("manifest")
        .map_or_else(|| out.join("scans.json"), PathBuf::from);
    let entries = manifest::select(&manifest, args.get("scans").unwrap_or("all"))?;
    let seed = match args.get("seed") {
        Some(v) => v.parse()?,
        None => 9u64,
    };
    if args.command == "sheet" {
        let places = args
            .values
            .iter()
            .filter(|(n, _)| n == "at")
            .map(|(_, v)| {
                let (x, y) = pair(v)?;
                Ok((x.parse()?, y.parse()?))
            })
            .collect::<Result<Vec<(usize, usize)>>>()?;
        return cmd_sheet::sheet(&entries, &out, chosen(&args, &out)?, &places);
    }
    // One scan at a time: at most one is in memory in a process.
    for entry in &entries {
        match args.command.as_str() {
            "tune" => cmd_real::tune(entry, &out)?,
            "real" => cmd_real::real(entry, &out, chosen(&args, &out)?)?,
            "synth" => cmd_synth::synth(entry, &out, chosen(&args, &out)?, seed)?,
            "pick" => cmd_sheet::pick(entry, &out, chosen(&args, &out)?)?,
            "bench" => cmd_bench::bench(entry, &out, chosen(&args, &out)?)?,
            "limits" => cmd_limits::limits(entry, &out, chosen(&args, &out)?, seed)?,
            _ => return Err(USAGE.into()),
        }
        eprintln!("{} {} done", args.command, entry.id);
    }
    Ok(())
}
