// Copyright 2026 The Atrinik Project
// SPDX-License-Identifier: MIT

//! A small bounded PNG reader for Classic face images.
//!
//! It decodes the non-interlaced PNG files the Classic content uses (greyscale,
//! RGB, palette, greyscale with alpha and RGBA; bit depths 1 to 16) into
//! straight-alpha RGBA8, then writes the ATX1 envelope the Tilewright preview
//! loads. Every length, size and checksum is checked; anything else (interlaced
//! images, unknown critical chunks, oversized images) is refused rather than
//! guessed. Ancillary chunks such as gamma and colour profiles are ignored, so
//! colours are used exactly as stored.

use std::fmt;

/// The largest side the preview accepts.
pub const MAXIMUM_SIDE: u32 = 8192;
/// The most pixels one ATX1 file of at most 16 MiB can hold.
pub const MAXIMUM_PIXELS: u64 = 4_194_301;
/// The largest PNG file this reader opens.
pub const MAXIMUM_FILE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PngError(pub &'static str);
impl fmt::Display for PngError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PNG refused: {}", self.0)
    }
}
impl std::error::Error for PngError {}
type Result<T> = std::result::Result<T, PngError>;
const fn refuse<T>(reason: &'static str) -> Result<T> {
    Err(PngError(reason))
}

/// A decoded image: straight-alpha RGBA8, rows from the top.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Rgba {
    /// The ATX1 envelope: `ATX1`, width and height as little-endian `u32`,
    /// then the pixels.
    #[must_use]
    pub fn atx1(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(12 + self.pixels.len());
        bytes.extend_from_slice(b"ATX1");
        bytes.extend_from_slice(&self.width.to_le_bytes());
        bytes.extend_from_slice(&self.height.to_le_bytes());
        bytes.extend_from_slice(&self.pixels);
        bytes
    }
}

#[derive(Clone, Copy)]
struct Header {
    width: u32,
    height: u32,
    depth: u8,
    color: u8,
}
impl Header {
    const fn channels(self) -> usize {
        match self.color {
            0 | 3 => 1,
            2 => 3,
            4 => 2,
            _ => 4,
        }
    }
    fn stride(self) -> Result<usize> {
        let bits = u64::from(self.width) * self.channels() as u64 * u64::from(self.depth);
        usize::try_from(bits.div_ceil(8)).or(refuse("row too large"))
    }
    fn pixel_bytes(self) -> usize {
        (self.channels() * usize::from(self.depth)).div_ceil(8)
    }
}

/// Decode one PNG file.
pub fn decode(bytes: &[u8]) -> Result<Rgba> {
    if bytes.len() > MAXIMUM_FILE_BYTES {
        return refuse("file too large");
    }
    let Some(mut rest) = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n") else {
        return refuse("not a PNG signature");
    };
    let mut header = None;
    let mut palette: Option<Vec<[u8; 4]>> = None;
    let mut key: Option<[u16; 3]> = None;
    let mut transparency: Option<Vec<u8>> = None;
    let mut compressed = Vec::new();
    let mut idat_state = 0u8; // 0 before, 1 inside, 2 after the IDAT run
    let mut ended = false;
    while !rest.is_empty() {
        if ended {
            return refuse("data after IEND");
        }
        if rest.len() < 12 {
            return refuse("truncated chunk");
        }
        let length = u32::from_be_bytes(rest[..4].try_into().expect("4 bytes"));
        if length > 0x7fff_ffff || (length as usize) > rest.len() - 12 {
            return refuse("chunk length out of range");
        }
        let length = length as usize;
        let kind: [u8; 4] = rest[4..8].try_into().expect("4 bytes");
        let data = &rest[8..8 + length];
        let stored = u32::from_be_bytes(rest[8 + length..12 + length].try_into().expect("4 bytes"));
        if crc32(&rest[4..8 + length]) != stored {
            return refuse("chunk CRC mismatch");
        }
        rest = &rest[12 + length..];
        if header.is_none() && &kind != b"IHDR" {
            return refuse("IHDR must come first");
        }
        if idat_state == 1 && &kind != b"IDAT" {
            idat_state = 2;
        }
        match &kind {
            b"IHDR" => {
                if header.is_some() || data.len() != 13 {
                    return refuse("bad IHDR");
                }
                let width = u32::from_be_bytes(data[..4].try_into().expect("4 bytes"));
                let height = u32::from_be_bytes(data[4..8].try_into().expect("4 bytes"));
                let (depth, color) = (data[8], data[9]);
                let valid = match color {
                    0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
                    3 => matches!(depth, 1 | 2 | 4 | 8),
                    2 | 4 | 6 => matches!(depth, 8 | 16),
                    _ => false,
                };
                if !valid || data[10] != 0 || data[11] != 0 {
                    return refuse("unsupported colour type, depth, compression or filter");
                }
                if data[12] != 0 {
                    return refuse("interlaced images are not supported");
                }
                if width == 0
                    || height == 0
                    || width > MAXIMUM_SIDE
                    || height > MAXIMUM_SIDE
                    || u64::from(width) * u64::from(height) > MAXIMUM_PIXELS
                {
                    return refuse("image size out of range");
                }
                header = Some(Header {
                    width,
                    height,
                    depth,
                    color,
                });
            }
            b"PLTE" => {
                let h = header.expect("checked");
                if palette.is_some()
                    || idat_state != 0
                    || data.is_empty()
                    || data.len() % 3 != 0
                    || data.len() / 3 > 256
                    || matches!(h.color, 0 | 4)
                {
                    return refuse("bad PLTE");
                }
                palette = Some(data.chunks(3).map(|c| [c[0], c[1], c[2], 255]).collect());
            }
            b"tRNS" => {
                let h = header.expect("checked");
                if transparency.is_some() || key.is_some() || idat_state != 0 {
                    return refuse("bad tRNS");
                }
                match h.color {
                    3 => {
                        let entries = palette.as_ref().map_or(0, Vec::len);
                        if palette.is_none() || data.len() > entries {
                            return refuse("tRNS longer than the palette");
                        }
                        transparency = Some(data.to_vec());
                    }
                    0 if data.len() == 2 => {
                        let gray = u16::from_be_bytes([data[0], data[1]]);
                        key = Some([gray, gray, gray]);
                    }
                    2 if data.len() == 6 => {
                        key = Some([
                            u16::from_be_bytes([data[0], data[1]]),
                            u16::from_be_bytes([data[2], data[3]]),
                            u16::from_be_bytes([data[4], data[5]]),
                        ]);
                    }
                    _ => return refuse("bad tRNS"),
                }
            }
            b"IDAT" => {
                if idat_state == 2 {
                    return refuse("IDAT chunks are not consecutive");
                }
                idat_state = 1;
                if compressed.len() + data.len() > MAXIMUM_FILE_BYTES {
                    return refuse("compressed data too large");
                }
                compressed.extend_from_slice(data);
            }
            b"IEND" => {
                if !data.is_empty() {
                    return refuse("bad IEND");
                }
                ended = true;
            }
            _ if kind[0].is_ascii_uppercase() => return refuse("unknown critical chunk"),
            _ => {}
        }
    }
    if !ended {
        return refuse("missing IEND");
    }
    let header = header.expect("IEND implies IHDR");
    if compressed.is_empty() {
        return refuse("missing IDAT");
    }
    let mut palette = match (header.color, palette) {
        (3, None) => return refuse("palette image without PLTE"),
        (3, Some(p)) => p,
        _ => Vec::new(),
    };
    if let Some(alpha) = transparency {
        for (entry, a) in palette.iter_mut().zip(alpha) {
            entry[3] = a;
        }
    }
    let stride = header.stride()?;
    let expected = (stride + 1)
        .checked_mul(header.height as usize)
        .ok_or(PngError("image too large"))?;
    let mut raw = zlib_decompress(&compressed, expected)?;
    unfilter(
        &mut raw,
        stride,
        header.pixel_bytes(),
        header.height as usize,
    )?;
    Ok(Rgba {
        width: header.width,
        height: header.height,
        pixels: expand(&raw, header, stride, &palette, key)?,
    })
}

fn unfilter(raw: &mut [u8], stride: usize, bpp: usize, rows: usize) -> Result<()> {
    for row in 0..rows {
        let start = row * (stride + 1);
        let filter = raw[start];
        let (before, current) = raw.split_at_mut(start + 1);
        let current = &mut current[..stride];
        let previous = (row > 0).then(|| &before[start - stride..start]);
        for i in 0..stride {
            let a = if i >= bpp { current[i - bpp] } else { 0 };
            let b = previous.map_or(0, |p| p[i]);
            let c = if i >= bpp {
                previous.map_or(0, |p| p[i - bpp])
            } else {
                0
            };
            let predicted = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => paeth(a, b, c),
                _ => return refuse("unknown row filter"),
            };
            current[i] = current[i].wrapping_add(predicted);
        }
    }
    Ok(())
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = (
        (p - i16::from(a)).abs(),
        (p - i16::from(b)).abs(),
        (p - i16::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn expand(
    raw: &[u8],
    h: Header,
    stride: usize,
    palette: &[[u8; 4]],
    key: Option<[u16; 3]>,
) -> Result<Vec<u8>> {
    let (width, height) = (h.width as usize, h.height as usize);
    let mut out = Vec::with_capacity(width * height * 4);
    let depth = usize::from(h.depth);
    for row in 0..height {
        let line = &raw[row * (stride + 1) + 1..(row + 1) * (stride + 1)];
        // One sample (channel value) at a sample index along the row.
        let sample = |index: usize| -> u16 {
            match depth {
                16 => u16::from_be_bytes([line[index * 2], line[index * 2 + 1]]),
                8 => u16::from(line[index]),
                _ => {
                    let bit = index * depth;
                    let shift = 8 - depth - bit % 8;
                    u16::from(line[bit / 8] >> shift) & ((1 << depth) - 1)
                }
            }
        };
        // Scale a sample to 8 bits: high byte of 16-bit, exact multiple below 8.
        let scale = |value: u16| -> u8 {
            match depth {
                16 => (value >> 8) as u8,
                8 => value as u8,
                _ => (u32::from(value) * 255 / ((1 << depth) - 1)) as u8,
            }
        };
        for x in 0..width {
            let pixel = match h.color {
                3 => *palette
                    .get(usize::from(sample(x)))
                    .ok_or(PngError("palette index out of range"))?,
                0 => {
                    let g = sample(x);
                    let a = if key == Some([g, g, g]) { 0 } else { 255 };
                    let g = scale(g);
                    [g, g, g, a]
                }
                2 => {
                    let rgb = [sample(x * 3), sample(x * 3 + 1), sample(x * 3 + 2)];
                    let a = if key == Some(rgb) { 0 } else { 255 };
                    [scale(rgb[0]), scale(rgb[1]), scale(rgb[2]), a]
                }
                4 => {
                    let g = scale(sample(x * 2));
                    [g, g, g, scale(sample(x * 2 + 1))]
                }
                _ => [
                    scale(sample(x * 4)),
                    scale(sample(x * 4 + 1)),
                    scale(sample(x * 4 + 2)),
                    scale(sample(x * 4 + 3)),
                ],
            };
            out.extend_from_slice(&pixel);
        }
    }
    Ok(out)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in bytes.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

struct Bits<'a> {
    bytes: &'a [u8],
    position: usize,
    bit: u32,
}
impl Bits<'_> {
    fn take(&mut self, count: u32) -> Result<u32> {
        let mut value = 0u32;
        for i in 0..count {
            let byte = *self
                .bytes
                .get(self.position)
                .ok_or(PngError("compressed data ends early"))?;
            value |= u32::from((byte >> self.bit) & 1) << i;
            self.bit += 1;
            if self.bit == 8 {
                self.bit = 0;
                self.position += 1;
            }
        }
        Ok(value)
    }
    fn align(&mut self) {
        if self.bit != 0 {
            self.bit = 0;
            self.position += 1;
        }
    }
}

/// A canonical Huffman code: how many codes of each length, and the symbols
/// in code order.
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}
impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self> {
        let mut counts = [0u16; 16];
        for &length in lengths {
            counts[usize::from(length)] += 1;
        }
        counts[0] = 0;
        // Refuse an over-subscribed code; an incomplete one is allowed (a
        // single distance code is legal) and fails only if an unused code
        // is read.
        let mut left = 1i32;
        for &count in &counts[1..] {
            left = left * 2 - i32::from(count);
            if left < 0 {
                return refuse("over-subscribed Huffman code");
            }
        }
        let mut offsets = [0u16; 16];
        for length in 1..15 {
            offsets[length + 1] = offsets[length] + counts[length];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                symbols[usize::from(offsets[usize::from(length)])] = symbol as u16;
                offsets[usize::from(length)] += 1;
            }
        }
        Ok(Self { counts, symbols })
    }
    fn decode(&self, bits: &mut Bits<'_>) -> Result<u16> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for length in 1..16 {
            code |= bits.take(1)? as i32;
            let count = i32::from(self.counts[length]);
            if code - count < first {
                return Ok(self.symbols[(index + code - first) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        refuse("invalid Huffman code")
    }
}

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

/// Inflate a zlib stream that must produce exactly `expected` bytes.
fn zlib_decompress(data: &[u8], expected: usize) -> Result<Vec<u8>> {
    if data.len() < 6 {
        return refuse("zlib stream too short");
    }
    let (cmf, flg) = (data[0], data[1]);
    if cmf & 0x0f != 8 || cmf >> 4 > 7 || (u16::from(cmf) * 256 + u16::from(flg)) % 31 != 0 {
        return refuse("bad zlib header");
    }
    if flg & 0x20 != 0 {
        return refuse("zlib preset dictionary");
    }
    let mut bits = Bits {
        bytes: &data[2..],
        position: 0,
        bit: 0,
    };
    let mut out: Vec<u8> = Vec::with_capacity(expected);
    loop {
        let last = bits.take(1)? == 1;
        match bits.take(2)? {
            0 => {
                bits.align();
                let at = bits.position;
                let header = bits
                    .bytes
                    .get(at..at + 4)
                    .ok_or(PngError("stored block ends early"))?;
                let length = u16::from_le_bytes([header[0], header[1]]);
                if length != !u16::from_le_bytes([header[2], header[3]]) {
                    return refuse("stored block length check");
                }
                let block = bits
                    .bytes
                    .get(at + 4..at + 4 + usize::from(length))
                    .ok_or(PngError("stored block ends early"))?;
                if out.len() + block.len() > expected {
                    return refuse("decompressed data too long");
                }
                out.extend_from_slice(block);
                bits.position = at + 4 + usize::from(length);
            }
            1 => {
                let mut lengths = [0u8; 288];
                lengths[..144].fill(8);
                lengths[144..256].fill(9);
                lengths[256..280].fill(7);
                lengths[280..].fill(8);
                let literal = Huffman::new(&lengths)?;
                let distance = Huffman::new(&[5u8; 30])?;
                inflate_block(&mut bits, &mut out, &literal, &distance, expected)?;
            }
            2 => {
                let literals = bits.take(5)? as usize + 257;
                let distances = bits.take(5)? as usize + 1;
                let codes = bits.take(4)? as usize + 4;
                if literals > 286 || distances > 30 {
                    return refuse("bad dynamic block counts");
                }
                const ORDER: [usize; 19] = [
                    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                ];
                let mut code_lengths = [0u8; 19];
                for &slot in &ORDER[..codes] {
                    code_lengths[slot] = bits.take(3)? as u8;
                }
                let code = Huffman::new(&code_lengths)?;
                let mut lengths = vec![0u8; literals + distances];
                let mut i = 0;
                while i < lengths.len() {
                    let symbol = code.decode(&mut bits)?;
                    let (value, repeat) = match symbol {
                        0..=15 => (symbol as u8, 1),
                        16 => {
                            if i == 0 {
                                return refuse("repeat with no previous length");
                            }
                            (lengths[i - 1], 3 + bits.take(2)? as usize)
                        }
                        17 => (0, 3 + bits.take(3)? as usize),
                        _ => (0, 11 + bits.take(7)? as usize),
                    };
                    if i + repeat > lengths.len() {
                        return refuse("code lengths overflow");
                    }
                    lengths[i..i + repeat].fill(value);
                    i += repeat;
                }
                if lengths[256] == 0 {
                    return refuse("no end-of-block code");
                }
                let literal = Huffman::new(&lengths[..literals])?;
                let distance = Huffman::new(&lengths[literals..])?;
                inflate_block(&mut bits, &mut out, &literal, &distance, expected)?;
            }
            _ => return refuse("reserved block type"),
        }
        if last {
            break;
        }
    }
    bits.align();
    let trailer = bits
        .bytes
        .get(bits.position..bits.position + 4)
        .ok_or(PngError("missing Adler-32"))?;
    if bits.position + 4 != bits.bytes.len() {
        return refuse("data after the zlib stream");
    }
    if u32::from_be_bytes(trailer.try_into().expect("4 bytes")) != adler32(&out) {
        return refuse("Adler-32 mismatch");
    }
    if out.len() != expected {
        return refuse("decompressed size differs from the image size");
    }
    Ok(out)
}

fn inflate_block(
    bits: &mut Bits<'_>,
    out: &mut Vec<u8>,
    literal: &Huffman,
    distance: &Huffman,
    expected: usize,
) -> Result<()> {
    loop {
        let symbol = literal.decode(bits)?;
        match symbol {
            0..=255 => {
                if out.len() >= expected {
                    return refuse("decompressed data too long");
                }
                out.push(symbol as u8);
            }
            256 => return Ok(()),
            257..=285 => {
                let index = usize::from(symbol - 257);
                let length = usize::from(LENGTH_BASE[index])
                    + bits.take(u32::from(LENGTH_EXTRA[index]))? as usize;
                let code = usize::from(distance.decode(bits)?);
                if code >= 30 {
                    return refuse("bad distance code");
                }
                let back = usize::from(DISTANCE_BASE[code])
                    + bits.take(u32::from(DISTANCE_EXTRA[code]))? as usize;
                if back > out.len() {
                    return refuse("distance before the start");
                }
                if out.len() + length > expected {
                    return refuse("decompressed data too long");
                }
                let start = out.len() - back;
                for i in 0..length {
                    out.push(out[start + i]);
                }
            }
            _ => return refuse("bad literal/length code"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut bytes = (data.len() as u32).to_be_bytes().to_vec();
        bytes.extend_from_slice(kind);
        bytes.extend_from_slice(data);
        let mut checked = kind.to_vec();
        checked.extend_from_slice(data);
        bytes.extend_from_slice(&crc32(&checked).to_be_bytes());
        bytes
    }
    /// A zlib stream of stored blocks, so tests need no compressor.
    fn stored(raw: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0x78, 0x01];
        let blocks: Vec<&[u8]> = if raw.is_empty() {
            vec![&[]]
        } else {
            raw.chunks(7).collect()
        };
        for (i, block) in blocks.iter().enumerate() {
            bytes.push(u8::from(i + 1 == blocks.len()));
            let length = block.len() as u16;
            bytes.extend_from_slice(&length.to_le_bytes());
            bytes.extend_from_slice(&(!length).to_le_bytes());
            bytes.extend_from_slice(block);
        }
        bytes.extend_from_slice(&adler32(raw).to_be_bytes());
        bytes
    }
    fn png(
        width: u32,
        height: u32,
        depth: u8,
        color: u8,
        extra: &[Vec<u8>],
        raw: &[u8],
    ) -> Vec<u8> {
        let mut header = width.to_be_bytes().to_vec();
        header.extend_from_slice(&height.to_be_bytes());
        header.extend_from_slice(&[depth, color, 0, 0, 0]);
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend(chunk(b"IHDR", &header));
        for e in extra {
            bytes.extend_from_slice(e);
        }
        bytes.extend(chunk(b"IDAT", &stored(raw)));
        bytes.extend(chunk(b"IEND", &[]));
        bytes
    }

    #[test]
    fn checksums_match_their_reference_values() {
        assert_eq!(crc32(b"IEND"), 0xae42_6082);
        assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
    }

    #[test]
    fn rgba_rows_and_every_filter_unfilter_exactly() {
        // 2x5 RGBA8; rows use filters None, Sub, Up, Average and Paeth.
        let rows: [[u8; 8]; 5] = [
            [10, 20, 30, 255, 40, 50, 60, 128],
            [1, 2, 3, 4, 5, 6, 7, 8],
            [9, 9, 9, 9, 9, 9, 9, 9],
            [100, 0, 50, 0, 7, 7, 7, 7],
            [3, 1, 4, 1, 5, 9, 2, 6],
        ];
        let mut raw = Vec::new();
        let mut previous = [0u8; 8];
        let mut expected = Vec::new();
        for (filter, row) in rows.iter().enumerate() {
            raw.push(filter as u8);
            for i in 0..8 {
                let a = if i >= 4 { row[i - 4] } else { 0 };
                let b = previous[i];
                let c = if i >= 4 { previous[i - 4] } else { 0 };
                let predicted = match filter {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                    _ => paeth(a, b, c),
                };
                raw.push(row[i].wrapping_sub(predicted));
            }
            previous = *row;
            expected.extend_from_slice(row);
        }
        let image = decode(&png(2, 5, 8, 6, &[], &raw)).unwrap();
        assert_eq!((image.width, image.height), (2, 5));
        assert_eq!(image.pixels, expected);
        let atx1 = image.atx1();
        assert_eq!(&atx1[..12], b"ATX1\x02\0\0\0\x05\0\0\0");
        assert_eq!(&atx1[12..], &expected[..]);
    }

    #[test]
    fn palette_transparency_and_low_depths_expand() {
        let plte = chunk(b"PLTE", &[255, 0, 0, 0, 255, 0, 0, 0, 255]);
        let trns = chunk(b"tRNS", &[0, 200]);
        // 2-bit palette, 3 pixels: indices 0, 1, 2 -> 0b00_01_10_00.
        let image = decode(&png(3, 1, 2, 3, &[plte, trns], &[0, 0b0001_1000])).unwrap();
        assert_eq!(image.pixels, [255, 0, 0, 0, 0, 255, 0, 200, 0, 0, 255, 255]);
        // 1-bit greyscale with key 1: white is transparent.
        let key = chunk(b"tRNS", &[0, 1]);
        let image = decode(&png(2, 1, 1, 0, &[key], &[0, 0b0100_0000])).unwrap();
        assert_eq!(image.pixels, [0, 0, 0, 255, 255, 255, 255, 0]);
        // 16-bit RGB keeps the high byte; the key compares the full sample.
        let key = chunk(b"tRNS", &[0x12, 0x34, 0, 0, 0xff, 0xff]);
        let raw = [
            0, 0x12, 0x34, 0, 0, 0xff, 0xff, 0x80, 0x00, 0x40, 0x00, 0x20, 0x00,
        ];
        let image = decode(&png(2, 1, 16, 2, &[key], &raw)).unwrap();
        assert_eq!(image.pixels, [0x12, 0, 0xff, 0, 0x80, 0x40, 0x20, 255]);
        // 8-bit grey with alpha.
        let image = decode(&png(1, 1, 8, 4, &[], &[0, 77, 66])).unwrap();
        assert_eq!(image.pixels, [77, 77, 77, 66]);
    }

    #[test]
    fn fixed_and_dynamic_huffman_streams_decode() {
        // Reference zlib output: `compressobj(9, DEFLATED, 15, 9, Z_FIXED)`
        // of b"\0abcabcabcabc", one fixed block with a back-reference.
        let fixed = [
            0x78, 0x01, 0x63, 0x48, 0x4c, 0x4a, 0x86, 0x23, 0x00, 0x1d, 0xe1, 0x04, 0x99,
        ];
        assert_eq!(
            zlib_decompress(&fixed, 13).unwrap(),
            b"\0abcabcabcabc".to_vec()
        );
        assert!(zlib_decompress(&fixed, 12).is_err());
        assert!(zlib_decompress(&fixed, 14).is_err());
        let mut corrupt = fixed;
        corrupt[12] ^= 1;
        assert!(zlib_decompress(&corrupt, 13).is_err());
        // Reference `zlib.compress(data, 9)` of "i*i % 97," for i in 0..60:
        // one dynamic-Huffman block.
        let expected: String = (0..60).map(|i| format!("{},", i * i % 97)).collect();
        let dynamic = [
            0x78, 0xda, 0x1d, 0x8c, 0xc9, 0x0d, 0x04, 0x41, 0x08, 0xc4, 0x12, 0xf2, 0xa3, 0xb9,
            0x21, 0xff, 0xc4, 0xb6, 0x76, 0x24, 0x84, 0x38, 0xec, 0x7a, 0x18, 0xc9, 0x61, 0x8d,
            0x17, 0xd1, 0xe4, 0xd1, 0xc9, 0x1a, 0x81, 0x27, 0x39, 0x8c, 0xe3, 0x84, 0xd1, 0xce,
            0x89, 0x08, 0xe6, 0x61, 0x4e, 0x05, 0x27, 0x5a, 0xae, 0x02, 0x34, 0x27, 0xf5, 0x58,
            0xba, 0xf0, 0x61, 0x97, 0x4a, 0xdc, 0x59, 0xa5, 0x29, 0xaa, 0x30, 0x63, 0x9b, 0x96,
            0xb1, 0x84, 0x63, 0x22, 0xb9, 0x60, 0x8b, 0x39, 0x46, 0x3d, 0xbe, 0xfa, 0x56, 0x1d,
            0xf5, 0xea, 0x3f, 0x24, 0x54, 0x82, 0x34, 0xc9, 0x3f, 0x1c, 0x12, 0x21, 0x3e,
        ];
        assert_eq!(
            zlib_decompress(&dynamic, expected.len()).unwrap(),
            expected.into_bytes()
        );
    }

    #[test]
    fn malformed_and_unsupported_files_are_refused() {
        let good = png(1, 1, 8, 6, &[], &[0, 1, 2, 3, 4]);
        assert!(decode(&good).is_ok());
        let mut bad_crc = good.clone();
        bad_crc[29] ^= 1;
        assert!(decode(&bad_crc).is_err());
        assert!(decode(&good[..good.len() - 1]).is_err());
        let mut trailing = good.clone();
        trailing.push(0);
        assert!(decode(&trailing).is_err());
        // Short pixel data, interlace, unknown critical chunk, bad filter,
        // missing palette, out-of-range palette index and huge sizes.
        assert!(decode(&png(1, 1, 8, 6, &[], &[0, 1, 2, 3])).is_err());
        let mut interlaced = good.clone();
        interlaced[28] = 1;
        let crc = crc32(&interlaced[12..29]).to_be_bytes();
        interlaced[29..33].copy_from_slice(&crc);
        assert!(decode(&interlaced).is_err());
        assert!(decode(&png(1, 1, 8, 6, &[chunk(b"ZZZZ", &[])], &[0, 1, 2, 3, 4])).is_err());
        assert!(decode(&png(1, 1, 8, 6, &[chunk(b"zzzz", &[])], &[0, 1, 2, 3, 4])).is_ok());
        assert!(decode(&png(1, 1, 8, 6, &[], &[5, 1, 2, 3, 4])).is_err());
        assert!(decode(&png(1, 1, 8, 3, &[], &[0, 0])).is_err());
        let plte = chunk(b"PLTE", &[1, 2, 3]);
        assert!(decode(&png(1, 1, 8, 3, &[plte], &[0, 1])).is_err());
        assert!(decode(&png(8193, 1, 8, 0, &[], &[])).is_err());
        assert!(decode(&png(2048, 2048, 8, 0, &[], &[])).is_err());
        assert!(decode(&png(0, 1, 8, 0, &[], &[])).is_err());
        assert!(decode(&png(1, 1, 3, 0, &[], &[0, 0])).is_err());
    }
}
