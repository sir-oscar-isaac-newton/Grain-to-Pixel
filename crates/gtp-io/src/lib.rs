//! File formats: 16-bit TIFF (docs/specification.md sections 5.1 and 9), hashing of originals,
//! colour-managed export (section 4.2 step 9), and RAW (NEF) input for RGB triplets.

mod export;
mod hash;
mod icc;
mod limits;
mod metadata;
mod raw;
#[cfg(test)]
mod testkit;
mod tiff;
mod tiff_strips;

pub use export::{
    encode_jpeg, encode_jpeg_bytes, encode_jpeg_grey, encode_jpeg_grey_bytes, encode_tiff16,
    encode_tiff16_grey, write_grey_output_tiff16, write_negative_tiff16, write_output_tiff16,
    JPEG_QUALITY,
};
pub use hash::{mark_read_only, sha256_file, sha256_file_with};
pub use icc::{
    grey_icc_profile, icc_profile, to_grey_output, to_output, Grey16Output, Tiff16Output,
};
pub use limits::Limits;
pub use metadata::{ExifDate, ExportMetadata};
pub use raw::{
    decode_nef, demosaic_bilinear, demosaic_channel, Cfa, RawDecoder, RawLinear, RawlerDecoder,
    MAX_RAW_FILE_BYTES,
};
pub use tiff::{
    from_f32_linear, inspect_tiff, merge_rgbi, read_tiff16, read_tiff16_single_strip, split_rgbi,
    to_f32_linear, write_tiff16, Compression, Tiff16, TiffLayout,
};
