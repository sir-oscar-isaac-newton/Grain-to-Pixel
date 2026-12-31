//! The probe's files: CSV rows with raw sums (so that runs side by side can be added up) and PNG.

use std::collections::HashMap;
use std::fs;
use std::io::BufWriter;
use std::path::Path;

use crate::convert::Rgb8;
use crate::Result;

/// A field may hold any text; commas would break the columns.
pub fn field(text: &str) -> String {
    text.replace(',', ";")
}

pub fn write_csv(path: &Path, header: &str, rows: &[String]) -> Result<()> {
    let mut text = String::from(header);
    text.push('\n');
    for row in rows {
        text.push_str(row);
        text.push('\n');
    }
    fs::write(path, text)?;
    Ok(())
}

pub type Row = HashMap<String, String>;

/// The rows of every `<prefix>_<something>.csv` in `dir`.
pub fn read_csvs(dir: &Path, prefix: &str) -> Result<Vec<Row>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with(prefix) && name.ends_with(".csv") {
            paths.push(path);
        }
    }
    paths.sort();
    let mut rows = Vec::new();
    for path in paths {
        let text = fs::read_to_string(path)?;
        let mut lines = text.lines();
        let header: Vec<&str> = lines.next().unwrap_or("").split(',').collect();
        for line in lines {
            rows.push(
                header
                    .iter()
                    .zip(line.split(','))
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            );
        }
    }
    Ok(rows)
}

pub fn text<'a>(row: &'a Row, key: &str) -> &'a str {
    row.get(key).map_or("", String::as_str)
}

pub fn number(row: &Row, key: &str) -> f64 {
    text(row, key).parse().unwrap_or(0.0)
}

pub fn write_png(path: &Path, picture: &Rgb8) -> Result<()> {
    let file = BufWriter::new(fs::File::create(path)?);
    let mut encoder = png::Encoder::new(
        file,
        u32::try_from(picture.width)?,
        u32::try_from(picture.height)?,
    );
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&picture.data)?;
    Ok(())
}
