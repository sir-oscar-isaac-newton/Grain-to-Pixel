//! The list of scans, a JSON file kept in `probe-out`.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Result;

#[derive(Debug, Clone, Deserialize)]
pub struct Entry {
    pub id: String,
    pub path: PathBuf,
    /// The infrared plane in a file of its own, as the app stores it beside a 3-channel scan.
    #[serde(default)]
    pub ir_path: Option<PathBuf>,
    /// "tune" or "score"; any other word keeps the scan out of both halves.
    pub role: String,
    pub stock: String,
}

#[derive(Debug, Deserialize)]
struct Manifest {
    scans: Vec<Entry>,
}

/// The entries that `which` names: "all", "tune", "score" or ids joined by commas.
pub fn select(path: &Path, which: &str) -> Result<Vec<Entry>> {
    let text = fs::read_to_string(path).map_err(|e| format!("manifest {}: {e}", path.display()))?;
    let manifest: Manifest = serde_json::from_str(&text)?;
    let wanted: Vec<&str> = which.split(',').collect();
    let out: Vec<Entry> = manifest
        .scans
        .into_iter()
        .filter(|e| which == "all" || which == e.role || wanted.contains(&e.id.as_str()))
        .collect();
    if out.is_empty() {
        return Err(format!("no scan of {} matches {which}", path.display()).into());
    }
    Ok(out)
}
