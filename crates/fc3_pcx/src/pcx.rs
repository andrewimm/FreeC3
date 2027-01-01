use crate::error::PcxError;

// PCX header is 128 bytes
const PCX_HEADER_SIZE: usize = 128;
const PCX_SIGNATURE: u8 = 0x0A;

/// The 256 colors of a PCX image, as red, green and blue.
pub type PcxPalette = [[u8; 3]; 256];

/// Represents a PCX image in RGBA8 format
pub struct PcxImage {
    pub width: u16,
    pub height: u16,
    pub data: Vec<u8>, // RGBA8 data, 4 bytes per pixel
}

impl PcxImage {
    /// Creates a new empty PCX image with the specified dimensions
    pub fn new(width: u16, height: u16) -> Self {
        let size = width as usize * height as usize * 4;
        PcxImage {
            width,
            height,
            data: vec![0; size],
        }
    }
}

/// The PCX header fields the decoder needs.
struct PcxHeader {
    x_min: u16,
    y_min: u16,
    x_max: u16,
    y_max: u16,
    bytes_per_line: u16,
}

impl PcxHeader {
    /// Parse PCX header from bytes
    fn from_bytes(bytes: &[u8]) -> Result<Self, PcxError> {
        if bytes.len() < PCX_HEADER_SIZE {
            return Err(PcxError::InvalidHeader);
        }

        if bytes[0] != PCX_SIGNATURE {
            return Err(PcxError::InvalidSignature);
        }

        // Only run-length encoding exists
        if bytes[2] != 1 {
            return Err(PcxError::UnsupportedEncoding);
        }

        let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        Ok(PcxHeader {
            x_min: word(4),
            y_min: word(6),
            x_max: word(8),
            y_max: word(10),
            bytes_per_line: word(66),
        })
    }

    /// Get image width
    fn width(&self) -> u16 {
        self.x_max - self.x_min + 1
    }

    /// Get image height
    fn height(&self) -> u16 {
        self.y_max - self.y_min + 1
    }
}

/// Reads a PCX image from a byte buffer
pub fn read_pcx(data: &[u8]) -> Result<PcxImage, PcxError> {
    read_pcx_with_transparency(data, |index| index >= 254)
}

/// Reads a PCX image, treating palette indices where `is_transparent(index)` returns true
/// as fully transparent pixels (alpha = 0).
pub fn read_pcx_with_transparency(
    data: &[u8],
    is_transparent: impl Fn(u8) -> bool,
) -> Result<PcxImage, PcxError> {
    let header = PcxHeader::from_bytes(data)?;

    let width = header.width();
    let height = header.height();

    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return Err(PcxError::InvalidDimensions);
    }

    // Resolve each palette index to its RGBA value once
    let palette_offset = palette_offset(data)?;
    let mut colors = [[0u8; 4]; 256];
    let (palette, _) = data[palette_offset..].as_chunks::<3>();
    for (index, rgb) in palette.iter().enumerate() {
        if !is_transparent(index as u8) {
            colors[index] = [rgb[0], rgb[1], rgb[2], 255];
        }
    }

    // Create the output image
    let mut image = PcxImage::new(width, height);

    // Decode the image data
    decode_pcx_data(
        &data[PCX_HEADER_SIZE..palette_offset - 1],
        &colors,
        &mut image,
        header.bytes_per_line,
    )?;

    Ok(image)
}

/// Where the 256-color palette starts: it is the last 768 bytes of the file, three
/// for each color, after a byte that marks it.
fn palette_offset(data: &[u8]) -> Result<usize, PcxError> {
    if data.len() < PCX_HEADER_SIZE + 769 || data[data.len() - 769] != 0x0C {
        return Err(PcxError::InvalidPalette);
    }
    Ok(data.len() - 768)
}

/// Reads the palette of a PCX image and leaves its pixels alone. Some files are kept
/// for their palette only, and hold a single pixel.
pub fn read_pcx_palette(data: &[u8]) -> Result<PcxPalette, PcxError> {
    PcxHeader::from_bytes(data)?;
    let mut palette = [[0u8; 3]; 256];
    let (colors, _) = data[palette_offset(data)?..].as_chunks::<3>();
    for (entry, rgb) in palette.iter_mut().zip(colors) {
        *entry = *rgb;
    }
    Ok(palette)
}

/// Decode PCX RLE-encoded data to RGBA8
fn decode_pcx_data(
    encoded_data: &[u8],
    colors: &[[u8; 4]; 256],
    image: &mut PcxImage,
    bytes_per_line: u16,
) -> Result<(), PcxError> {
    let mut bytes = encoded_data.iter().copied();
    let mut output_index = 0;

    // Decode each scanline
    for _ in 0..image.height {
        let mut line_index = 0;

        // Decode until we've read bytes_per_line or reached the end of the data
        while line_index < bytes_per_line {
            let Some(byte) = bytes.next() else {
                break;
            };

            // The top two bits mark a run: a length, then the value to repeat
            let (run_length, value) = if byte & 0xC0 == 0xC0 {
                let value = bytes.next().ok_or(PcxError::DecodingError)?;
                (u16::from(byte & 0x3F), value)
            } else {
                (1, byte)
            };

            // Only write pixels within image width; the rest is line padding
            let visible = run_length.min(image.width.saturating_sub(line_index));
            let end = output_index + usize::from(visible) * 4;
            let (pixels, _) = image.data[output_index..end].as_chunks_mut::<4>();
            pixels.fill(colors[usize::from(value)]);
            output_index = end;
            line_index += run_length;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pcx_header_parsing() {
        // Create a fake PCX header for testing
        let mut header_data = [0u8; PCX_HEADER_SIZE];
        header_data[0] = PCX_SIGNATURE;
        header_data[1] = 5; // Version 3.0
        header_data[2] = 1; // RLE encoding
        header_data[3] = 8; // 8 bits per pixel

        // Set dimensions (32x32)
        header_data[4] = 0; // x_min low byte
        header_data[5] = 0; // x_min high byte
        header_data[6] = 0; // y_min low byte
        header_data[7] = 0; // y_min high byte
        header_data[8] = 31; // x_max low byte
        header_data[9] = 0; // x_max high byte
        header_data[10] = 31; // y_max low byte
        header_data[11] = 0; // y_max high byte

        // Set color planes to 1
        header_data[65] = 1;

        // Set bytes per line to 32
        header_data[66] = 32;
        header_data[67] = 0;

        let header = PcxHeader::from_bytes(&header_data).unwrap();
        assert_eq!(header.width(), 32);
        assert_eq!(header.height(), 32);
    }

    /// A PCX file with a grey-ramp palette, where index `i` is `(i, i, i)`.
    fn pcx_file(width: u8, height: u8, bytes_per_line: u8, encoded: &[u8]) -> Vec<u8> {
        let mut data = vec![0u8; PCX_HEADER_SIZE];
        data[0] = PCX_SIGNATURE;
        data[2] = 1;
        data[8] = width - 1;
        data[10] = height - 1;
        data[66] = bytes_per_line;
        data.extend_from_slice(encoded);
        data.push(0x0C);
        data.extend((0..=255u8).flat_map(|i| [i, i, i]));
        data
    }

    #[test]
    fn test_runs_literals_and_line_padding_decode() {
        // 3x2 with one padding byte per line: a run that spills into the
        // padding, then three literals and a padding run.
        let file = pcx_file(3, 2, 4, &[0xC4, 7, 1, 2, 0xC1, 255, 0xC1, 9]);
        let image = read_pcx(&file).unwrap();

        let grey = |i| [i, i, i, 255];
        let expected = [grey(7), grey(7), grey(7), grey(1), grey(2), [0; 4]];
        assert_eq!(image.data, expected.concat());
    }

    #[test]
    fn test_transparency_predicate_chooses_clear_pixels() {
        let file = pcx_file(2, 1, 2, &[70, 0xC1, 255]);
        let image = read_pcx_with_transparency(&file, |i| i == 70).unwrap();
        assert_eq!(image.data, [[0; 4], [255; 4]].concat());
    }

    #[test]
    fn test_palette_is_read_without_the_pixels() {
        // The pixel data is cut short: only the palette is asked for
        let file = pcx_file(2, 1, 2, &[0xC2]);
        let palette = read_pcx_palette(&file).unwrap();
        assert_eq!(palette[0], [0, 0, 0]);
        assert_eq!(palette[63], [63, 63, 63]);
        assert_eq!(palette[255], [255, 255, 255]);
    }

    #[test]
    fn test_palette_of_a_file_without_one_is_an_error() {
        let mut file = pcx_file(2, 1, 2, &[1, 2]);
        let marker = file.len() - 769;
        file[marker] = 0;
        assert!(matches!(
            read_pcx_palette(&file),
            Err(PcxError::InvalidPalette)
        ));
        assert!(matches!(
            read_pcx_palette(&file[..200]),
            Err(PcxError::InvalidPalette)
        ));
        assert!(matches!(
            read_pcx_palette(&[0; 40]),
            Err(PcxError::InvalidHeader)
        ));
    }

    #[test]
    fn test_run_without_a_value_is_a_decoding_error() {
        let file = pcx_file(2, 1, 2, &[0xC2]);
        assert!(matches!(read_pcx(&file), Err(PcxError::DecodingError)));
    }
}
