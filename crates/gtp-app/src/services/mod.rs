//! Use-case services over the feature crates. Each is called by a thin Tauri command.

pub mod capture;
pub mod capture_control;
pub mod capture_levels;
pub mod counters;
pub mod develop;
pub mod diagnostics;
pub mod dust;
#[cfg(test)]
mod dust_tests;
pub mod export;
mod export_metadata;
mod export_negative;
mod film_recipe;
pub mod flat_field;
pub mod flat_field_capture;
pub mod focus;
mod full_size_turn;
#[cfg(test)]
mod full_size_turn_tests;
pub mod import;
pub mod import_triplets;
pub mod library;
pub mod roll_frame;
pub mod scan;
pub mod scan_preview;
pub mod settings;
pub mod tags_search;
pub mod thumbnails;
pub mod triplets;
pub mod verify;

#[cfg(test)]
pub(crate) mod testkit;
