//! Deflate-compressed 16-bit TIFF images whose strips are compressed on all cores.
//!
//! The file is laid out as the `tiff` crate's own image encoder lays it out (the same tags, strips
//! and order of writes), so at one level it holds the same bytes; only the work is shared out.

use std::io::{self, Seek, Write};

use rayon::prelude::*;
use tiff::encoder::colortype::ColorType;
use tiff::encoder::compression::{CompressionAlgorithm, Deflate, DeflateLevel};
use tiff::encoder::{DirectoryEncoder, Rational, TiffEncoder, TiffKindStandard, TiffValue};
use tiff::tags::{CompressionMethod, Predictor, ResolutionUnit, Tag};
use tiff::{TiffError, TiffFormatError, TiffResult};

/// The level for scans and finished pictures: on 3 scans and 8 pictures the files are the size they
/// are at [`SMALL_LEVEL`] (-1.3% to +0.1%), in a quarter of the time.
pub(crate) const FAST_LEVEL: DeflateLevel = DeflateLevel::Fast;
/// The level for the camera's unconverted values, which [`FAST_LEVEL`] stores 29% larger (the three
/// planes of a triplet).
pub(crate) const SMALL_LEVEL: DeflateLevel = DeflateLevel::Balanced;

/// About how many bytes of samples go into one strip, as in the `tiff` crate.
const STRIP_BYTES: usize = 1_000_000;

/// Writes one image of colour type `C` into `encoder`, Deflate-compressed at `level` with the
/// horizontal predictor. `tags` adds the caller's own tags to the image directory, before the
/// strips. The encoder's own compression and predictor settings are not used.
///
/// A size of zero, data that does not match the size, a size or offset a TIFF cannot hold and a
/// failed write are errors; the first one is returned. The writer then holds a part of a file, so
/// the caller must throw it away.
pub(crate) fn write_deflated<C, W>(
    encoder: &mut TiffEncoder<W>,
    (width, height): (u32, u32),
    data: &[u16],
    level: DeflateLevel,
    tags: impl FnOnce(&mut DirectoryEncoder<'_, W, TiffKindStandard>) -> TiffResult<()>,
) -> TiffResult<()>
where
    C: ColorType<Inner = u16>,
    W: Write + Seek,
{
    if width == 0 || height == 0 {
        return Err(TiffError::FormatError(TiffFormatError::InvalidDimensions(
            width, height,
        )));
    }
    let channels = C::BITS_PER_SAMPLE.len();
    let row = usize::try_from(width)?
        .checked_mul(channels)
        .ok_or(TiffError::IntSizeError)?;
    let samples = row
        .checked_mul(usize::try_from(height)?)
        .ok_or(TiffError::IntSizeError)?;
    if data.len() != samples {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("expected {samples} samples, got {}", data.len()),
        )
        .into());
    }
    let row_bytes = row.checked_mul(2).ok_or(TiffError::IntSizeError)?;
    let rows = STRIP_BYTES.div_ceil(row_bytes);
    // One row, or rows that add up to less than two strips' bytes: this cannot overflow.
    let strip = rows * row;

    // The order of these writes is the order of the bytes in the file.
    let mut directory = encoder.image_directory()?;
    directory.write_tag(Tag::ImageWidth, width)?;
    directory.write_tag(Tag::ImageLength, height)?;
    directory.write_tag(Tag::Compression, CompressionMethod::Deflate.to_u16())?;
    directory.write_tag(Tag::Predictor, Predictor::Horizontal.to_u16())?;
    directory.write_tag(Tag::PhotometricInterpretation, C::TIFF_VALUE.to_u16())?;
    directory.write_tag(Tag::RowsPerStrip, u32::try_from(rows)?)?;
    directory.write_tag(Tag::SamplesPerPixel, u16::try_from(channels)?)?;
    directory.write_tag(Tag::XResolution, Rational { n: 1, d: 1 })?;
    directory.write_tag(Tag::YResolution, Rational { n: 1, d: 1 })?;
    directory.write_tag(Tag::ResolutionUnit, ResolutionUnit::None)?;
    tags(&mut directory)?;

    let (mut offsets, mut byte_counts) = (Vec::new(), Vec::new());
    // Two strips per thread at a time bounds the memory and keeps every core busy. The grouping
    // has no effect on the bytes: each strip is compressed on its own and written in file order.
    let group = strip.saturating_mul(rayon::current_num_threads().saturating_mul(2));
    for group in data.chunks(group) {
        let packed: Vec<io::Result<Vec<u8>>> = group
            .par_chunks(strip)
            .map(|samples| compress::<C>(samples, row, level))
            .collect();
        for packed in packed {
            let packed = packed?;
            offsets.push(u32::try_from(directory.write_data(packed.as_slice())?)?);
            byte_counts.push(u32::try_from(packed.len())?);
        }
    }

    directory.write_tag(Tag::BitsPerSample, C::BITS_PER_SAMPLE)?;
    let formats: Vec<u16> = C::SAMPLE_FORMAT.iter().map(|f| f.to_u16()).collect();
    directory.write_tag(Tag::SampleFormat, formats.as_slice())?;
    directory.write_tag(Tag::StripOffsets, offsets.as_slice())?;
    directory.write_tag(Tag::StripByteCounts, byte_counts.as_slice())?;
    directory.finish()
}

/// One strip as it goes into the file: each row as differences from the pixel to the left, then
/// deflated.
fn compress<C>(strip: &[u16], row: usize, level: DeflateLevel) -> io::Result<Vec<u8>>
where
    C: ColorType<Inner = u16>,
{
    // `horizontal_predict` silently leaves out what does not fit, so the whole strip is reserved.
    let mut predicted = Vec::with_capacity(strip.len());
    for row in strip.chunks_exact(row) {
        C::horizontal_predict(row, &mut predicted);
    }
    let mut packed = Vec::new();
    // The samples in this machine's byte order, which is the one the file header declares.
    Deflate::with_level(level).write_to(&mut packed, &predicted.as_slice().data())?;
    Ok(packed)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{Cursor, SeekFrom};

    use gtp_core::{AppError, ErrorCode};
    use tiff::encoder::colortype::{Gray16, RGB16, RGBA16};
    use tiff::encoder::Compression;

    use super::*;
    use crate::testkit::TempFile;
    use crate::tiff::write_through_temp;

    /// A ramp with noise in the low bits and the extreme values now and then, deterministic.
    fn samples(len: usize) -> Vec<u16> {
        let mut state = 7_u32;
        (0..len)
            .map(|i| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                match i % 101 {
                    0 => 0,
                    1 => u16::MAX,
                    _ => ((i / 5) as u32 % 50_000 + (state >> 24)) as u16,
                }
            })
            .collect()
    }

    /// The file of the `tiff` crate's own image encoder.
    fn by_the_crate<C: ColorType<Inner = u16>>(
        (width, height): (u32, u32),
        data: &[u16],
        level: DeflateLevel,
    ) -> Vec<u8> {
        let mut file = Cursor::new(Vec::new());
        TiffEncoder::new(&mut file)
            .unwrap()
            .with_compression(Compression::Deflate(level))
            .with_predictor(Predictor::Horizontal)
            .write_image::<C>(width, height, data)
            .unwrap();
        file.into_inner()
    }

    fn write_to<C: ColorType<Inner = u16>>(
        writer: impl Write + Seek,
        size: (u32, u32),
        data: &[u16],
        level: DeflateLevel,
    ) -> TiffResult<()> {
        let mut encoder = TiffEncoder::new(writer)?;
        write_deflated::<C, _>(&mut encoder, size, data, level, |_| Ok(()))
    }

    fn by_strips<C: ColorType<Inner = u16>>(
        size: (u32, u32),
        data: &[u16],
        level: DeflateLevel,
    ) -> Vec<u8> {
        let mut file = Cursor::new(Vec::new());
        write_to::<C>(&mut file, size, data, level).unwrap();
        file.into_inner()
    }

    fn assert_same_as_the_crate<C: ColorType<Inner = u16>>() {
        let channels = C::BITS_PER_SAMPLE.len();
        let row_bytes = 600 * channels * 2;
        let rows = u32::try_from(STRIP_BYTES.div_ceil(row_bytes)).unwrap();
        // Rows wider than a strip: one row a strip.
        let wide = u32::try_from(STRIP_BYTES / (channels * 2) + 3).unwrap();
        let sizes = [
            (1, 1),
            (7, 3),
            // Several strips, the last one short.
            (600, 3 * rows + rows / 3),
            (wide, 3),
        ];
        for (width, height) in sizes {
            let data = samples(width as usize * height as usize * channels);
            for level in [DeflateLevel::Balanced, DeflateLevel::Fast] {
                let ours = by_strips::<C>((width, height), &data, level);
                let theirs = by_the_crate::<C>((width, height), &data, level);
                // Not `assert_eq`: a failure would print megabytes.
                assert!(
                    ours == theirs,
                    "{width}x{height}x{channels}, {level:?}: {} against {} bytes",
                    ours.len(),
                    theirs.len()
                );
            }
        }
    }

    #[test]
    fn the_file_is_byte_for_byte_the_one_of_the_tiff_crate() {
        assert_same_as_the_crate::<Gray16>();
        assert_same_as_the_crate::<RGB16>();
        assert_same_as_the_crate::<RGBA16>();
    }

    #[test]
    fn the_file_does_not_depend_on_the_number_of_threads() {
        // Six strips, so one and two threads need several groups and seven need one.
        let size = (500, 5500);
        let data = samples(500 * 5500);
        let expected = by_the_crate::<Gray16>(size, &data, FAST_LEVEL);
        for threads in [1, 2, 7] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            let file = pool.install(|| by_strips::<Gray16>(size, &data, FAST_LEVEL));
            assert!(file == expected, "{threads} threads");
        }
    }

    /// A writer that takes `left` bytes and then fails, numbering its failures.
    struct FailAfter<W> {
        inner: W,
        left: usize,
        failures: u32,
    }

    impl<W> FailAfter<W> {
        fn new(inner: W, left: usize) -> Self {
            Self {
                inner,
                left,
                failures: 0,
            }
        }
    }

    impl<W: Write> Write for FailAfter<W> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.left == 0 && !bytes.is_empty() {
                self.failures += 1;
                return Err(io::Error::other(format!("failure {}", self.failures)));
            }
            let taken = self.inner.write(&bytes[..bytes.len().min(self.left)])?;
            self.left -= taken;
            Ok(taken)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.inner.flush()
        }
    }

    impl<W: Seek> Seek for FailAfter<W> {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.inner.seek(position)
        }
    }

    #[test]
    fn a_failed_write_at_any_point_returns_the_first_error() {
        // Three strips.
        let size = (500, 2500);
        let data = samples(500 * 2500);
        let len = by_strips::<Gray16>(size, &data, FAST_LEVEL).len();
        // The header, the tags before the strips, each part of the strips and the directory.
        for left in [
            0,
            3,
            8,
            12,
            len / 6,
            len / 2,
            len * 5 / 6,
            len - 40,
            len - 1,
        ] {
            let writer = FailAfter::new(Cursor::new(Vec::new()), left);
            let err = write_to::<Gray16>(writer, size, &data, FAST_LEVEL).unwrap_err();
            assert!(
                matches!(&err, TiffError::IoError(io) if io.to_string() == "failure 1"),
                "after {left} bytes: {err}"
            );
        }
    }

    #[test]
    fn a_write_that_fails_among_the_strips_leaves_the_old_file_and_no_temporary_one() {
        let path = TempFile::new("io-strips-fail", "a.tif");
        fs::write(&path, b"the file that was there").unwrap();
        let data = samples(500 * 2500);
        let err = write_through_temp(&path, |writer| {
            let writer = FailAfter::new(writer, 200_000);
            write_to::<Gray16>(writer, (500, 2500), &data, FAST_LEVEL)
                .map_err(|err| AppError::new(ErrorCode::Io, "failed").with_details(err.to_string()))
        })
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::Io);
        assert!(format!("{err:?}").contains("failure 1"), "{err:?}");
        assert_eq!(fs::read(&path).unwrap(), b"the file that was there");
        let left: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, ["a.tif"]);
    }

    #[test]
    fn zero_sizes_and_data_that_does_not_match_are_errors_before_anything_is_written() {
        let refused = |size, len: usize| {
            let mut file = Cursor::new(Vec::new());
            let err = write_to::<RGBA16>(&mut file, size, &vec![0; len], FAST_LEVEL);
            assert_eq!(file.into_inner().len(), 8, "only the header: {size:?}");
            err.unwrap_err()
        };
        for size in [(0, 5), (5, 0), (0, 0)] {
            assert!(
                matches!(
                    refused(size, 0),
                    TiffError::FormatError(TiffFormatError::InvalidDimensions(..))
                ),
                "{size:?}"
            );
        }
        for len in [0, 23, 25, 48] {
            assert!(
                matches!(
                    refused((3, 2), len),
                    TiffError::IoError(io) if io.kind() == io::ErrorKind::InvalidData
                ),
                "{len} samples"
            );
        }
        assert!(matches!(
            refused((u32::MAX, u32::MAX), 4),
            TiffError::IntSizeError
        ));
    }
}
