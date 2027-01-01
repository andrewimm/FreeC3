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
    /// Number of direction sequences (e.g. 8 for N/NE/E/SE/S/SW/W/NW); 1 for a file
    /// that was not made for Civ3 and has no directions
    pub num_animations: u16,
    /// Frames per direction (excluding the ring frame)
    pub animation_length: u16,
    /// RGBA data for all frames stored as one continuous buffer
    pub frame_data: Vec<u8>,
}

// FLIC file format constants
/// Magic number for FLC files (vs FLI)
const FLC_MAGIC: u16 = 0xAF12;
/// Magic number of a frame, among the blocks that follow the header
const FRAME_MAGIC: u16 = 0xF1FA;

const FLIC_HEADER_SIZE: usize = 128;
const FRAME_HEADER_SIZE: usize = 16;
const CHUNK_HEADER_SIZE: usize = 6;

const CHUNK_COLOR_256: u16 = 4;
const CHUNK_DELTA_FLC: u16 = 7;
const CHUNK_COLOR_64: u16 = 11;
const CHUNK_DELTA_FLI: u16 = 12;
const CHUNK_BLACK: u16 = 13;
const CHUNK_BYTE_RUN: u16 = 15;
const CHUNK_LITERAL: u16 = 16;

/// What the tool that wrote Civ3's animations left in bytes it never filled in: the
/// size of most palette chunks, and a gap after each chunk of literal pixels.
const FILLER: u8 = 0xCD;
const FILLER_SIZE: u32 = 0xCDCD_CDCD;
const FILLER_GAP: usize = 16;

/// The most a decoded animation may take, so that a header with absurd numbers is
/// turned down instead of being given the memory it asks for. The largest animation
/// of the game is a fortieth of this.
const MAX_DECODED_BYTES: usize = 1 << 30;

/// RGBA value of each palette index.
type Palette = [[u8; 4]; 256];

/// Bytes read front to back. Asking for more than there are is a corrupted chunk.
#[derive(Clone, Copy)]
struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], FlicError> {
        if count > self.data.len() {
            return Err(FlicError::CorruptedChunk);
        }
        let (taken, rest) = self.data.split_at(count);
        self.data = rest;
        Ok(taken)
    }

    fn u8(&mut self) -> Result<u8, FlicError> {
        Ok(self.take(1)?[0])
    }

    fn i8(&mut self) -> Result<i8, FlicError> {
        Ok(self.u8()? as i8)
    }

    fn u16(&mut self) -> Result<u16, FlicError> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, FlicError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }
}

/// What the indices of a picture stand for.
#[derive(Clone, Copy, PartialEq)]
enum Colors {
    /// A sprite to draw over the map: the last indices are haze, shadow and nothing
    Sprite,
    /// Every index is the color the palette gives it
    Opaque,
    /// A sprite of a unit: as `Sprite`, but the first indices are not colors of the
    /// sprite's own. They stand for the colors of whoever owns the unit
    Team,
}

/// How many palette indices, from the first on, stand for colors of a unit's owner.
/// The first 16 are shades of the owner's color, from light to dark. The other 48
/// come in pairs: a color mixed with the owner's, and the same color plain.
pub const TEAM_COLORS: usize = 64;

/// The alpha of a pixel that `read_flic_team` leaves for the owner's color. No other
/// pixel of a sprite has it: haze and shadow have their own steps of alpha.
pub const TEAM_ALPHA: u8 = 254;

/// Read a FLIC animation from a byte buffer, as a sprite: some palette indices stand
/// for haze, for shadow or for nothing at all.
pub fn read_flic(data: &[u8]) -> Result<FlicAnimation, FlicError> {
    decode(data, Colors::Sprite)
}

/// Read a FLIC animation that fills its whole frame, such as the portrait of a leader:
/// every palette index is a color of its own.
pub fn read_flic_opaque(data: &[u8]) -> Result<FlicAnimation, FlicError> {
    decode(data, Colors::Opaque)
}

/// Read the FLIC animation of a unit, as `read_flic` does, but leave the pixels that
/// take the color of the unit's owner to whoever draws the sprite. Such a pixel
/// comes back as `[index, 0, 0, TEAM_ALPHA]`, with `index` below `TEAM_COLORS`: the
/// entry to look up in the owner's colors. The file's own colors for these indices
/// are those of a stand-in owner, and are not used.
pub fn read_flic_team(data: &[u8]) -> Result<FlicAnimation, FlicError> {
    decode(data, Colors::Team)
}

fn decode(data: &[u8], colors: Colors) -> Result<FlicAnimation, FlicError> {
    let mut file = Reader { data };
    let mut header = Reader {
        data: file
            .take(FLIC_HEADER_SIZE)
            .map_err(|_| FlicError::InvalidHeader)?,
    };
    header.u32()?;
    if header.u16()? != FLC_MAGIC {
        return Err(FlicError::UnsupportedType);
    }
    let frames_in_header = header.u16()?;
    let width = header.u16()?;
    let height = header.u16()?;
    header.u32()?;
    let frame_delay = header.u32()?;
    header.take(76)?;
    // Civ3's own header fields: directions, and frames per direction. A file from
    // another tool has neither: it is one run of the frames its header counts
    let (num_animations, animation_length) = match (header.u16()?, header.u16()?) {
        (0, _) => (1, frames_in_header),
        civ3 => civ3,
    };
    // each animation has a ring frame (same as the first frame), which isn't
    // counted in the frame count
    let frames = usize::from(num_animations) * (usize::from(animation_length) + 1);
    let frame_count = u16::try_from(frames).map_err(|_| FlicError::InvalidHeader)?;

    if width == 0 || height == 0 {
        return Err(FlicError::InvalidDimensions);
    }
    let pixels_per_frame = usize::from(width) * usize::from(height);
    let bytes_per_frame = pixels_per_frame * 4;
    if bytes_per_frame.saturating_mul(frames) > MAX_DECODED_BYTES {
        return Err(FlicError::InvalidDimensions);
    }

    let mut animation = FlicAnimation {
        width,
        height,
        frame_count,
        frame_delay,
        num_animations,
        animation_length,
        frame_data: vec![0; bytes_per_frame * frames],
    };

    // Decode the animation data
    let mut palette: Palette = [[0xff; 4]; 256];
    let mut picture: Vec<u8> = vec![0; pixels_per_frame];

    for rgba_frame in animation.frame_data.chunks_exact_mut(bytes_per_frame) {
        let (chunk_count, mut frame) = next_frame(&mut file)?;
        for _ in 0..chunk_count {
            apply_chunk(&mut frame, usize::from(width), &mut palette, &mut picture)?;
        }
        match colors {
            Colors::Sprite => write_rgba(&picture, &sprite_colors(&palette), rgba_frame),
            Colors::Opaque => write_rgba(&picture, &palette, rgba_frame),
            Colors::Team => write_rgba(&picture, &team_colors(&palette), rgba_frame),
        }
    }

    Ok(animation)
}

/// The next frame of a file: how many chunks it has, and the bytes they are in. Blocks
/// that are not frames, such as the settings some tools put first, are passed over.
fn next_frame<'a>(file: &mut Reader<'a>) -> Result<(u16, Reader<'a>), FlicError> {
    loop {
        let mut header = *file;
        let size = header.u32()? as usize;
        let magic = header.u16()?;
        let chunk_count = header.u16()?;
        if size < FRAME_HEADER_SIZE {
            return Err(FlicError::CorruptedChunk);
        }
        let block = file.take(size)?;
        if magic == FRAME_MAGIC {
            let chunks = Reader {
                data: &block[FRAME_HEADER_SIZE..],
            };
            return Ok((chunk_count, chunks));
        }
    }
}

/// Read the next chunk of a frame and apply it to the palette or the picture.
fn apply_chunk(
    frame: &mut Reader,
    width: usize,
    palette: &mut Palette,
    picture: &mut [u8],
) -> Result<(), FlicError> {
    if let Some(gap) = frame.data.get(..FILLER_GAP) {
        if gap.iter().all(|&byte| byte == FILLER) {
            frame.take(FILLER_GAP)?;
        }
    }

    let mut body = *frame;
    let size = body.u32()?;
    let chunk_type = body.u16()?;
    let unread = body.data.len();
    match chunk_type {
        CHUNK_COLOR_256 => decode_palette(&mut body, palette, |value| value)?,
        // Six bits a color: spread them over the eight
        CHUNK_COLOR_64 => decode_palette(&mut body, palette, |value| {
            (value << 2) | ((value >> 4) & 3)
        })?,
        CHUNK_DELTA_FLC => decode_delta_flc(&mut body, width, picture)?,
        CHUNK_DELTA_FLI => decode_delta_fli(&mut body, width, picture)?,
        CHUNK_BYTE_RUN => decode_byte_run(&mut body, width, picture)?,
        CHUNK_LITERAL => picture.copy_from_slice(body.take(picture.len())?),
        CHUNK_BLACK => picture.fill(0),
        // Nothing an animation needs, such as the small preview of its first frame
        _ => {}
    }

    let read = CHUNK_HEADER_SIZE + unread - body.data.len();
    let size = if size == FILLER_SIZE {
        read
    } else {
        size as usize
    };
    if size < read {
        return Err(FlicError::CorruptedChunk);
    }
    frame.take(size)?;
    Ok(())
}

/// Apply a palette chunk: packets that each skip some entries and replace the ones
/// after them.
fn decode_palette(
    body: &mut Reader,
    palette: &mut Palette,
    to_eight_bits: fn(u8) -> u8,
) -> Result<(), FlicError> {
    let packet_count = body.u16()?;
    let mut index = 0;

    for _ in 0..packet_count {
        index += usize::from(body.u8()?);
        let change_count = match body.u8()? {
            0 => 256,
            count => usize::from(count),
        };
        let entries = palette
            .get_mut(index..index + change_count)
            .ok_or(FlicError::CorruptedChunk)?;
        for entry in entries {
            let rgb = body.take(3)?;
            *entry = [
                to_eight_bits(rgb[0]),
                to_eight_bits(rgb[1]),
                to_eight_bits(rgb[2]),
                0xff,
            ];
        }
        index += change_count;
    }
    Ok(())
}

/// Row `y` of a picture, which a corrupted chunk can put outside of it.
fn row_mut(picture: &mut [u8], width: usize, y: usize) -> Result<&mut [u8], FlicError> {
    y.checked_mul(width)
        .and_then(|start| picture.get_mut(start..start.checked_add(width)?))
        .ok_or(FlicError::CorruptedChunk)
}

/// Apply a DELTA_FLC chunk, which rewrites parts of the previous frame two
/// pixels at a time.
fn decode_delta_flc(body: &mut Reader, width: usize, picture: &mut [u8]) -> Result<(), FlicError> {
    // number of rows to change
    let row_count = body.u16()?;
    let mut y = 0;

    for _ in 0..row_count {
        // Words whose top two bits say what they are come before the packet count:
        // rows to skip, or the last pixel of a row of odd width
        let packet_count = loop {
            let word = body.u16()?;
            match word >> 14 {
                0b00 => break word,
                0b11 => y += usize::from(word.wrapping_neg()),
                0b10 => {
                    let row = row_mut(picture, width, y)?;
                    row[width - 1] = word as u8;
                }
                _ => return Err(FlicError::CorruptedChunk),
            }
        };
        if packet_count == 0 {
            y += 1;
            continue;
        }

        let row = row_mut(picture, width, y)?;
        let mut x = 0;
        for _ in 0..packet_count {
            x += usize::from(body.u8()?);
            let count = body.i8()?;
            let length = usize::from(count.unsigned_abs()) * 2;
            let pixels = row
                .get_mut(x..x + length)
                .ok_or(FlicError::CorruptedChunk)?;
            if count < 0 {
                // a single word, repeated
                let word = body.take(2)?;
                for pair in pixels.as_chunks_mut::<2>().0 {
                    pair.copy_from_slice(word);
                }
            } else {
                pixels.copy_from_slice(body.take(length)?);
            }
            x += length;
        }
        y += 1;
    }
    Ok(())
}

/// Apply a DELTA_FLI chunk, the older way to rewrite parts of the previous frame: a
/// pixel at a time, with the rows it changes in one block.
fn decode_delta_fli(body: &mut Reader, width: usize, picture: &mut [u8]) -> Result<(), FlicError> {
    let first_row = usize::from(body.u16()?);
    let row_count = usize::from(body.u16()?);

    for y in first_row..first_row + row_count {
        let row = row_mut(picture, width, y)?;
        let packet_count = body.u8()?;
        let mut x = 0;
        for _ in 0..packet_count {
            x += usize::from(body.u8()?);
            let count = body.i8()?;
            let length = usize::from(count.unsigned_abs());
            let pixels = row
                .get_mut(x..x + length)
                .ok_or(FlicError::CorruptedChunk)?;
            if count < 0 {
                pixels.fill(body.u8()?);
            } else {
                pixels.copy_from_slice(body.take(length)?);
            }
            x += length;
        }
    }
    Ok(())
}

/// Decode a BYTE_RUN chunk, which holds a whole frame as run-length packets.
fn decode_byte_run(body: &mut Reader, width: usize, picture: &mut [u8]) -> Result<(), FlicError> {
    for row in picture.chunks_exact_mut(width) {
        // Each row starts with a packet count, which isn't needed
        body.u8()?;
        let mut x = 0;
        while x < width {
            let count = body.i8()?;
            let length = usize::from(count.unsigned_abs());
            let pixels = row
                .get_mut(x..x + length)
                .ok_or(FlicError::CorruptedChunk)?;
            if count < 0 {
                // literal pixels
                pixels.copy_from_slice(body.take(length)?);
            } else {
                // a single pixel, repeated
                pixels.fill(body.u8()?);
            }
            x += length;
        }
    }
    Ok(())
}

/// The colors of a sprite: its palette, but for the indices that are not colors.
fn sprite_colors(palette: &Palette) -> Palette {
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
    colors
}

/// The colors of a unit's sprite: those of any sprite, with the indices that stand
/// for the owner's colors marked as such.
fn team_colors(palette: &Palette) -> Palette {
    let mut colors = sprite_colors(palette);
    for (index, color) in colors[..TEAM_COLORS].iter_mut().enumerate() {
        *color = [index as u8, 0, 0, TEAM_ALPHA];
    }
    colors
}

/// Convert an indexed frame to RGBA.
fn write_rgba(indexed: &[u8], colors: &Palette, rgba: &mut [u8]) {
    let (pixels, _) = rgba.as_chunks_mut::<4>();
    for (pixel, &index) in pixels.iter_mut().zip(indexed) {
        *pixel = colors[usize::from(index)];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The header of a file as Civ3's tools write it. With no directions it is the
    /// header of any other tool, which only counts its frames.
    fn header(width: u16, height: u16, directions: u16, length: u16) -> Vec<u8> {
        let mut data = vec![0u8; FLIC_HEADER_SIZE];
        data[4..6].copy_from_slice(&FLC_MAGIC.to_le_bytes());
        data[6..8].copy_from_slice(&length.to_le_bytes());
        data[8..10].copy_from_slice(&width.to_le_bytes());
        data[10..12].copy_from_slice(&height.to_le_bytes());
        data[16] = 100;
        data[96..98].copy_from_slice(&directions.to_le_bytes());
        data[98..100].copy_from_slice(&length.to_le_bytes());
        data
    }

    fn chunk(chunk_type: u16, body: &[u8]) -> Vec<u8> {
        let mut bytes = (6 + body.len() as u32).to_le_bytes().to_vec();
        bytes.extend_from_slice(&chunk_type.to_le_bytes());
        bytes.extend_from_slice(body);
        bytes
    }

    /// A block of the file: a frame, or with another magic number something else.
    fn block(magic: u16, chunk_count: u16, body: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0u8; 16];
        bytes[0..4].copy_from_slice(&(16 + body.len() as u32).to_le_bytes());
        bytes[4..6].copy_from_slice(&magic.to_le_bytes());
        bytes[6..8].copy_from_slice(&chunk_count.to_le_bytes());
        bytes.extend_from_slice(body);
        bytes
    }

    fn frame(chunks: &[Vec<u8>]) -> Vec<u8> {
        block(FRAME_MAGIC, chunks.len() as u16, &chunks.concat())
    }

    /// A palette chunk that sets entries 1 and 2.
    fn two_colors() -> Vec<u8> {
        chunk(CHUNK_COLOR_256, &[1, 0, 1, 2, 10, 20, 30, 40, 50, 60])
    }

    const ONE: [u8; 4] = [10, 20, 30, 255];
    const TWO: [u8; 4] = [40, 50, 60, 255];
    /// An index the palette chunk has not set.
    const UNSET: [u8; 4] = [255; 4];

    /// The pixels of every frame, as palette colors.
    fn pixels(animation: &FlicAnimation) -> Vec<[u8; 4]> {
        let pixels = animation.frame_data.chunks_exact(4);
        pixels.map(|p| [p[0], p[1], p[2], p[3]]).collect()
    }

    /// A 4x2 animation of one direction: a frame that the chunks make from a
    /// picture of index 1 throughout, and its ring frame.
    fn one_frame_of(chunks: &[Vec<u8>]) -> Vec<u8> {
        let mut data = header(4, 2, 1, 1);
        data.extend(frame(&[
            two_colors(),
            chunk(CHUNK_BYTE_RUN, &[1, 4, 1, 1, 4, 1]),
        ]));
        data.extend(frame(chunks));
        data
    }

    #[test]
    fn test_palette_byte_run_and_delta_frames_decode() {
        // 4x2, one direction with one frame plus its ring frame.
        let mut data = header(4, 2, 1, 1);
        // Row 0: two literals and a run of two. Row 1: a run of four.
        let byte_run = chunk(CHUNK_BYTE_RUN, &[2, 0xFE, 1, 2, 2, 254, 1, 4, 248]);
        data.extend(frame(&[two_colors(), byte_run]));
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
        let clear = [0; 4];
        let shadow = [0, 0, 0, 255];
        let first = [ONE, TWO, clear, clear, shadow, shadow, shadow, shadow];
        let faint = [0, 0, 0, 0];
        let second = [ONE, TWO, clear, clear, TWO, ONE, faint, UNSET];
        assert_eq!(pixels(&animation), [first, second].concat());
    }

    #[test]
    fn test_haze_indices_are_white_and_more_solid_as_they_rise() {
        // The palette's own entries for the haze are a filler color
        let palette: Palette = [[0, 255, 0, 255]; 256];

        let colors = sprite_colors(&palette);

        assert_eq!(colors[223], [0, 255, 0, 255]);
        assert_eq!(colors[224], [255, 255, 255, 15]);
        assert_eq!(colors[231], [255, 255, 255, 127]);
        assert_eq!(colors[239], [255, 255, 255, 255]);
    }

    #[test]
    fn test_team_indices_are_left_to_be_colored_and_no_others() {
        // 4x1: indices 0, 63, 64 and the background
        let mut data = header(4, 1, 1, 1);
        let picture = chunk(CHUNK_LITERAL, &[0, 63, 64, 255]);
        data.extend(frame(&[two_colors(), picture]));
        data.extend(frame(&[]));

        let team = read_flic_team(&data).unwrap();
        let plain = read_flic(&data).unwrap();

        let marked = |index| [index, 0, 0, TEAM_ALPHA];
        assert_eq!(pixels(&team)[..4], [marked(0), marked(63), UNSET, [0; 4]]);
        assert_eq!(pixels(&plain)[..4], [UNSET, UNSET, UNSET, [0; 4]]);
    }

    #[test]
    fn test_team_alpha_is_no_alpha_of_haze_or_shadow() {
        let colors = sprite_colors(&[[9, 9, 9, 255]; 256]);
        assert!(colors.iter().all(|color| color[3] != TEAM_ALPHA));
    }

    #[test]
    fn test_delta_skips_many_rows_and_sets_the_last_pixel_of_an_odd_row() {
        // 3 wide and 100 high: all of index 1, then a change to row 70 alone
        let mut data = header(3, 100, 1, 1);
        let rows: Vec<u8> = (0..100).flat_map(|_| [1, 3, 1]).collect();
        data.extend(frame(&[two_colors(), chunk(CHUNK_BYTE_RUN, &rows)]));
        // Skip 70 rows (the word is -70), put index 2 in the row's last pixel (the
        // word's top bits are 10), then one packet: a word of index 2 twice
        let delta = chunk(
            CHUNK_DELTA_FLC,
            &[1, 0, 0xBA, 0xFF, 2, 0x80, 1, 0, 0, 0xFF, 2, 2],
        );
        data.extend(frame(&[delta]));

        let animation = read_flic(&data).unwrap();

        let second = &pixels(&animation)[300..];
        assert_eq!(second[69 * 3..70 * 3], [ONE; 3]);
        assert_eq!(second[70 * 3..71 * 3], [TWO; 3]);
        assert_eq!(second[71 * 3..72 * 3], [ONE; 3]);
    }

    #[test]
    fn test_older_delta_changes_rows_a_pixel_at_a_time() {
        // From row 1 on, one row: skip a pixel, two literals, then one repeated once
        let delta = chunk(CHUNK_DELTA_FLI, &[1, 0, 1, 0, 2, 1, 2, 2, 0, 0, 0xFF, 2]);

        let animation = read_flic(&one_frame_of(&[delta])).unwrap();

        let second = &pixels(&animation)[8..];
        assert_eq!(second, [ONE, ONE, ONE, ONE, ONE, TWO, UNSET, TWO]);
    }

    #[test]
    fn test_literal_and_black_chunks_replace_the_whole_picture() {
        let literal = chunk(CHUNK_LITERAL, &[2, 1, 2, 1, 0, 0, 2, 2]);
        let animation = read_flic(&one_frame_of(&[literal])).unwrap();
        let second = &pixels(&animation)[8..];
        assert_eq!(second, [TWO, ONE, TWO, ONE, UNSET, UNSET, TWO, TWO]);

        let black = chunk(CHUNK_BLACK, &[]);
        let animation = read_flic(&one_frame_of(&[black])).unwrap();
        assert_eq!(pixels(&animation)[8..], [UNSET; 8]);
    }

    #[test]
    fn test_six_bit_palette_is_spread_over_eight_bits() {
        let palette = chunk(CHUNK_COLOR_64, &[1, 0, 1, 1, 63, 32, 0]);

        let animation = read_flic(&one_frame_of(&[palette])).unwrap();

        assert_eq!(pixels(&animation)[8], [255, 130, 0, 255]);
    }

    #[test]
    fn test_filler_left_by_the_games_tools_is_read_past() {
        // As those tools write it: literal pixels, a gap they never filled in, then a
        // palette whose size they never filled in either
        let literal = chunk(CHUNK_LITERAL, &[1, 1, 2, 2, 1, 1, 2, 2]);
        let mut palette = two_colors();
        palette[0..4].copy_from_slice(&FILLER_SIZE.to_le_bytes());
        let mut data = header(4, 2, 1, 0);
        let chunks = [literal, vec![FILLER; FILLER_GAP], palette].concat();
        data.extend(block(FRAME_MAGIC, 2, &chunks));

        let animation = read_flic(&data).unwrap();

        assert_eq!(pixels(&animation), [ONE, ONE, TWO, TWO, ONE, ONE, TWO, TWO]);
    }

    #[test]
    fn test_file_of_another_tool_is_one_direction_of_its_frames() {
        // No directions in the header, a block of settings before the first frame
        // and a preview picture in it
        let mut data = header(4, 2, 0, 1);
        data.extend(block(0xF100, 0, &[7; 20]));
        let preview = chunk(18, &[9; 11]);
        let picture = chunk(CHUNK_BYTE_RUN, &[1, 4, 1, 1, 4, 255]);
        data.extend(frame(&[preview, two_colors(), picture]));
        data.extend(frame(&[]));

        let animation = read_flic(&data).unwrap();
        assert_eq!(animation.num_animations, 1);
        assert_eq!(animation.animation_length, 1);
        assert_eq!(animation.frame_count, 2);
        let clear = [0; 4];
        let first = [ONE, ONE, ONE, ONE, clear, clear, clear, clear];
        assert_eq!(pixels(&animation), [first, first].concat());

        // Read as a picture that fills its frame, the last index is a color too
        let opaque = read_flic_opaque(&data).unwrap();
        assert_eq!(pixels(&opaque)[4..8], [UNSET; 4]);
    }

    #[test]
    fn test_header_asking_for_too_much_is_refused() {
        // More frames than the count can hold
        let data = header(4, 2, 300, 300);
        assert!(matches!(read_flic(&data), Err(FlicError::InvalidHeader)));
        // More pixels than any animation has
        let data = header(60000, 60000, 8, 15);
        assert!(matches!(
            read_flic(&data),
            Err(FlicError::InvalidDimensions)
        ));
        // Frames that the file does not hold
        let data = header(4, 2, 8, 15);
        assert!(matches!(read_flic(&data), Err(FlicError::CorruptedChunk)));
    }

    #[test]
    fn test_chunks_that_reach_outside_the_picture_are_errors() {
        let corrupted = |chunk: Vec<u8>| {
            let result = read_flic(&one_frame_of(&[chunk]));
            matches!(result, Err(FlicError::CorruptedChunk))
        };

        // A run of five pixels in a row of four
        assert!(corrupted(chunk(CHUNK_BYTE_RUN, &[1, 5, 1, 1, 4, 1])));
        // A change to the third row of two
        assert!(corrupted(chunk(
            CHUNK_DELTA_FLC,
            &[1, 0, 0xFE, 0xFF, 1, 0, 0, 1, 2, 2]
        )));
        // Three words in a row of four pixels
        assert!(corrupted(chunk(
            CHUNK_DELTA_FLC,
            &[1, 0, 1, 0, 0, 0xFD, 2, 2]
        )));
        assert!(corrupted(chunk(CHUNK_DELTA_FLI, &[2, 0, 1, 0, 0])));
        // Palette entries past the last one
        assert!(corrupted(chunk(CHUNK_COLOR_256, &[1, 0, 255, 2, 0, 0, 0])));
        // Fewer literal pixels than the picture has
        assert!(corrupted(chunk(CHUNK_LITERAL, &[1, 2, 3])));
        // A chunk that says it is shorter than its own header
        let mut short = chunk(CHUNK_BLACK, &[]);
        short[0] = 2;
        assert!(corrupted(short));
    }

    /// A file with every kind of chunk in it.
    fn every_chunk() -> Vec<u8> {
        let mut data = header(4, 2, 0, 5);
        data.extend(block(0xF100, 0, &[7; 20]));
        let run = chunk(CHUNK_BYTE_RUN, &[2, 0xFE, 1, 2, 2, 254, 1, 4, 248]);
        data.extend(frame(&[chunk(18, &[9; 11]), two_colors(), run]));
        let delta = [1, 0, 0xFF, 0xFF, 2, 0x80, 1, 0, 0, 1, 2, 1];
        data.extend(frame(&[chunk(CHUNK_DELTA_FLC, &delta)]));
        let older = [1, 0, 1, 0, 2, 1, 2, 2, 0, 0, 0xFF, 2];
        data.extend(frame(&[chunk(CHUNK_DELTA_FLI, &older)]));
        data.extend(frame(&[chunk(CHUNK_COLOR_64, &[1, 0, 1, 1, 63, 32, 0])]));
        data.extend(frame(&[chunk(CHUNK_BLACK, &[])]));
        let mut palette = two_colors();
        palette[0..4].copy_from_slice(&FILLER_SIZE.to_le_bytes());
        let literal = chunk(CHUNK_LITERAL, &[1, 1, 2, 2, 1, 1, 2, 2]);
        let chunks = [literal, vec![FILLER; FILLER_GAP], palette].concat();
        data.extend(block(FRAME_MAGIC, 2, &chunks));
        data
    }

    #[test]
    fn test_damaged_files_are_errors_and_never_panics() {
        let whole = every_chunk();
        assert_eq!(read_flic(&whole).unwrap().frame_count, 6);

        // Cut short anywhere
        for length in 0..whole.len() {
            assert!(read_flic(&whole[..length]).is_err(), "cut at {length}");
        }
        // Any one byte changed, to values that flip signs, sizes and counts. Many
        // of these still decode: what matters is that every one of them returns
        for at in 0..whole.len() {
            for value in [0x00, 0x01, 0x7F, 0x80, 0xC0, 0xCD, 0xFE, 0xFF] {
                let mut damaged = whole.clone();
                damaged[at] = value;
                let _ = read_flic(&damaged);
                let _ = read_flic_opaque(&damaged);
            }
        }
    }
}
