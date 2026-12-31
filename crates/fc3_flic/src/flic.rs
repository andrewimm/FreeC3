use crate::error::FlicError;

#[derive(Debug)]
pub struct FlicAnimation {
    /// Width of the animation in pixels
    pub width: u16,
    /// Height of the animation in pixels
    pub height: u16,
    /// Number of frames in the animation
    pub frame_count: u16,
    /// Delay between frames in milliseconds
    pub frame_delay: u32,
    /// Number of direction sequences (e.g. 8 for N/NE/E/SE/S/SW/W/NW)
    pub num_animations: u16,
    /// Frames per direction (excluding the ring frame)
    pub animation_length: u16,
    /// RGBA data for all frames stored as one continuous buffer
    pub frame_data: Vec<u8>,
}

// FLIC file format constants
/// Magic number for FLC files (vs FLI)
const FLC_MAGIC: u16 = 0xAF12;

const FLIC_HEADER_SIZE: usize = 128;
const FRAME_HEADER_SIZE: usize = 16;
const CHUNK_HEADER_SIZE: usize = 6;

const CHUNK_COLOR_256: u16 = 4;
const CHUNK_DELTA_FLC: u16 = 7;
const CHUNK_COLOR_64: u16 = 11;
const CHUNK_BLACK: u16 = 13;
const CHUNK_BYTE_RUN: u16 = 15;
const CHUNK_LITERAL: u16 = 16;

/// RGBA value of each palette index.
type Palette = [[u8; 4]; 256];

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

/// Read a FLIC animation from a byte buffer
pub fn read_flic(data: &[u8]) -> Result<FlicAnimation, FlicError> {
    // Parse header
    if data.len() < FLIC_HEADER_SIZE {
        return Err(FlicError::InvalidHeader);
    }
    if u16_at(data, 4) != FLC_MAGIC {
        return Err(FlicError::UnsupportedType);
    }

    let width = u16_at(data, 8);
    let height = u16_at(data, 10);
    let frame_delay = u32_at(data, 16);
    // Civ3's own header fields: directions, and frames per direction
    let num_animations = u16_at(data, 96);
    let animation_length = u16_at(data, 98);
    // each animation has a ring frame (same as the first frame), which isn't
    // counted in the frame count
    let frame_count = num_animations * (animation_length + 1);

    if width == 0 || height == 0 {
        return Err(FlicError::InvalidDimensions);
    }

    let pixels_per_frame = width as usize * height as usize;
    let bytes_per_frame = pixels_per_frame * 4;

    let mut animation = FlicAnimation {
        width,
        height,
        frame_count,
        frame_delay,
        num_animations,
        animation_length,
        frame_data: vec![0; bytes_per_frame * frame_count as usize],
    };

    // Decode the animation data
    let mut read_offset = FLIC_HEADER_SIZE;
    let mut palette: Palette = [[0xff; 4]; 256];
    let mut indexed_frame: Vec<u8> = vec![0; pixels_per_frame];

    for rgba_frame in animation.frame_data.chunks_exact_mut(bytes_per_frame) {
        let frame_start = read_offset;
        let frame = &data[read_offset..];
        if frame.len() < FRAME_HEADER_SIZE {
            return Err(FlicError::CorruptedChunk);
        }
        let frame_size = u32_at(frame, 0);
        let chunk_count = u16_at(frame, 6);
        read_offset += FRAME_HEADER_SIZE;

        for _ in 0..chunk_count {
            // Not cut to the chunk's stated size, which is not always right
            let chunk = &data[read_offset..];
            if chunk.len() < CHUNK_HEADER_SIZE {
                return Err(FlicError::CorruptedChunk);
            }
            let chunk_size = u32_at(chunk, 0);
            let chunk_body = &chunk[CHUNK_HEADER_SIZE..];
            match u16_at(chunk, 4) {
                CHUNK_COLOR_256 => decode_palette(chunk_body, &mut palette),
                CHUNK_DELTA_FLC => decode_delta(chunk_body, width, &mut indexed_frame),
                CHUNK_BYTE_RUN => decode_byte_run(chunk_body, width, &mut indexed_frame),
                CHUNK_COLOR_64 => unimplemented!("64 COLOR PALETTE"),
                CHUNK_BLACK => unimplemented!("BLACK FRAME"),
                CHUNK_LITERAL => unimplemented!("LITERAL FRAME"),
                other => unimplemented!("UNKNOWN CHUNK TYPE {}", other),
            }
            read_offset += if chunk_size == 0xcdcdcdcd {
                // known bug in FlicAnim for palettes, but these palettes
                // have known size
                // 6 bytes for header, 2 bytes for packet count, 2 for skip and
                // count, and then 256 3-byte colors
                6 + 2 + 2 + 256 * 3
            } else {
                chunk_size as usize
            };
        }

        write_rgba(&indexed_frame, &palette, rgba_frame);
        read_offset = frame_start + frame_size as usize;
    }

    Ok(animation)
}

/// Apply a COLOR_256 chunk: packets that each skip some entries and replace
/// the ones after them.
fn decode_palette(data: &[u8], palette: &mut Palette) {
    let packet_count = u16_at(data, 0);
    let mut offset = 2;
    let mut index = 0;

    for _ in 0..packet_count {
        index += data[offset] as usize;
        let change_count = match data[offset + 1] {
            0 => 256,
            count => count as usize,
        };
        offset += 2;
        for _ in 0..change_count {
            palette[index] = [data[offset], data[offset + 1], data[offset + 2], 0xff];
            offset += 3;
            index += 1;
        }
    }
}

/// Apply a DELTA_FLC chunk, which rewrites parts of the previous frame two
/// pixels at a time.
fn decode_delta(data: &[u8], width: u16, frame: &mut [u8]) {
    // number of rows to change
    let row_count = u16_at(data, 0);
    let mut offset = 2;
    let mut current_row = 0;

    for _ in 0..row_count {
        // Words with the top bit set come before the packet count: either rows
        // to skip, or the last pixel of an odd-width row.
        let mut skip_rows = 0;
        let mut low_order_pad: Option<u8> = None;
        while data[offset] & 0x80 != 0 && low_order_pad.is_none() {
            if data[offset] & 0x40 != 0 {
                skip_rows += !u16_at(data, offset) + 1;
            } else {
                low_order_pad = Some(data[offset + 1]);
            }
            offset += 2;
        }

        current_row += skip_rows;

        let mut index = (current_row * width) as usize;

        let packet_count = u16_at(data, offset);
        offset += 2;

        for _ in 0..packet_count {
            index += data[offset] as usize;
            let packet_type = data[offset + 1];
            offset += 2;

            if packet_type & 0x80 == 0 {
                // packet is a count of words to copy
                for _ in 0..packet_type {
                    frame[index] = data[offset];
                    frame[index + 1] = data[offset + 1];
                    offset += 2;
                    index += 2;
                }
            } else {
                // packet has a single word to be copied
                let copies = !packet_type + 1;
                let word = [data[offset], data[offset + 1]];
                let end = index + usize::from(copies) * 2;
                for pair in frame[index..end].chunks_exact_mut(2) {
                    pair.copy_from_slice(&word);
                }
                index = end;
                offset += 2;
            }
        }
        if let Some(pad) = low_order_pad {
            if index & 1 == 0 {
                println!("Even number of pixels, padding shouldn't be needed");
            } else {
                frame[index] = pad;
            }
        }
        current_row += 1;
    }
}

/// Decode a BYTE_RUN chunk, which holds a whole frame as run-length packets.
fn decode_byte_run(data: &[u8], width: u16, frame: &mut [u8]) {
    let width = width as usize;
    // Each row starts with a packet count, which isn't needed
    let mut offset = 1;
    let mut index = 0;

    while index < frame.len() {
        let current_y = index / width;

        let packet_type = data[offset];
        offset += 1;
        if packet_type & 0x80 != 0 {
            // copy literal pixels
            let length = usize::from(!packet_type + 1);
            frame[index..index + length].copy_from_slice(&data[offset..offset + length]);
            offset += length;
            index += length;
        } else {
            // repeat a single pixel
            let length = usize::from(packet_type);
            let value = data[offset];
            frame[index..index + length].fill(value);
            offset += 1;
            index += length;
        }

        if index / width > current_y {
            // skip a new packet-count
            offset += 1;
        }
    }
}

/// Convert an indexed frame to RGBA.
fn write_rgba(indexed: &[u8], palette: &Palette, rgba: &mut [u8]) {
    let mut colors = *palette;
    // Haze values (224-239), used for smoke and for soft edges: white, more solid as
    // the index rises. The palette holds no color of its own for them
    for (step, color) in colors[224..240].iter_mut().enumerate() {
        *color = [255, 255, 255, ((step + 1) * 255 / 16) as u8];
    }
    // Shadow values (248-253): semi-transparent black
    for (level, color) in colors[248..254].iter_mut().rev().enumerate() {
        *color = [0, 0, 0, (level * 255 / 5) as u8];
    }
    // Fully transparent (background)
    colors[254..].fill([0; 4]);

    for (pixel, &index) in rgba.chunks_exact_mut(4).zip(indexed) {
        pixel.copy_from_slice(&colors[usize::from(index)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(chunk_type: u16, body: &[u8]) -> Vec<u8> {
        let mut bytes = (6 + body.len() as u32).to_le_bytes().to_vec();
        bytes.extend_from_slice(&chunk_type.to_le_bytes());
        bytes.extend_from_slice(body);
        bytes
    }

    fn frame(chunks: &[Vec<u8>]) -> Vec<u8> {
        let size = 16 + chunks.iter().map(Vec::len).sum::<usize>();
        let mut bytes = vec![0u8; 16];
        bytes[0..4].copy_from_slice(&(size as u32).to_le_bytes());
        bytes[6..8].copy_from_slice(&(chunks.len() as u16).to_le_bytes());
        bytes.extend(chunks.concat());
        bytes
    }

    #[test]
    fn test_palette_byte_run_and_delta_frames_decode() {
        // 4x2, one direction with one frame plus its ring frame.
        let mut data = vec![0u8; 128];
        data[4..6].copy_from_slice(&FLC_MAGIC.to_le_bytes());
        data[8] = 4;
        data[10] = 2;
        data[16] = 100;
        data[96] = 1;
        data[98] = 1;
        // Skip one entry, then set entries 1 and 2.
        let palette = chunk(CHUNK_COLOR_256, &[1, 0, 1, 2, 10, 20, 30, 40, 50, 60]);
        // Row 0: two literals and a run of two. Row 1: a run of four.
        let byte_run = chunk(CHUNK_BYTE_RUN, &[2, 0xFE, 1, 2, 2, 254, 1, 4, 248]);
        data.extend(frame(&[palette, byte_run]));
        // One changed row, after skipping one: a literal word, a skip of zero
        // and a repeated word.
        let delta = chunk(
            CHUNK_DELTA_FLC,
            &[1, 0, 0xFF, 0xFF, 2, 0, 0, 1, 2, 1, 0, 0xFF, 253, 0],
        );
        data.extend(frame(&[delta]));

        let animation = read_flic(&data).unwrap();

        assert_eq!(animation.frame_count, 2);
        assert_eq!(animation.frame_delay, 100);
        let one = [10, 20, 30, 255];
        let two = [40, 50, 60, 255];
        let clear = [0; 4];
        let shadow = [0, 0, 0, 255];
        let first = [one, two, clear, clear, shadow, shadow, shadow, shadow];
        let faint = [0, 0, 0, 0];
        let unset = [255; 4];
        let second = [one, two, clear, clear, two, one, faint, unset];
        assert_eq!(animation.frame_data, [first, second].concat().concat());
    }

    #[test]
    fn test_haze_indices_are_white_and_more_solid_as_they_rise() {
        // The palette's own entries for the haze are a filler color
        let palette: Palette = [[0, 255, 0, 255]; 256];
        let mut rgba = [0u8; 16];

        write_rgba(&[223, 224, 231, 239], &palette, &mut rgba);

        assert_eq!(rgba[0..4], [0, 255, 0, 255]);
        assert_eq!(rgba[4..8], [255, 255, 255, 15]);
        assert_eq!(rgba[8..12], [255, 255, 255, 127]);
        assert_eq!(rgba[12..16], [255, 255, 255, 255]);
    }
}
