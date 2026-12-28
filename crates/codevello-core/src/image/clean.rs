//! Reads the size of an image and leaves out its metadata: the place and time of a photo, the
//! camera, comments and whatever was appended to the file. The picture itself is copied as it
//! is and never decoded.

use super::ImageFormat;

type Size = (u32, u32);

/// The image without metadata and its width and height. `None` for one that is cut off or
/// contradicts itself.
pub(super) fn clean(format: ImageFormat, bytes: &[u8]) -> Option<(Vec<u8>, Size)> {
    match format {
        ImageFormat::Png => png(bytes),
        ImageFormat::Jpeg => jpeg(bytes),
        ImageFormat::Webp => webp(bytes),
        ImageFormat::Gif => gif(bytes),
    }
}

/// Takes slices off the front of a file.
struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|taken| taken[0])
    }
}

fn number(bytes: &[u8]) -> u32 {
    bytes
        .iter()
        .fold(0, |sum, byte| sum << 8 | u32::from(*byte))
}

fn number_le(bytes: &[u8]) -> u32 {
    let bytes = bytes.iter().rev();
    bytes.fold(0, |sum, byte| sum << 8 | u32::from(*byte))
}

fn length(bytes: &[u8]) -> Option<usize> {
    usize::try_from(number(bytes)).ok()
}

/// Chunks that say how the picture is to be shown. Everything else that is not needed to
/// decode it goes, and with it the frames of an animation after the first.
const PNG_KEPT: [&[u8]; 9] = [
    b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"cICP", b"sBIT", b"pHYs", b"bKGD",
];

fn png(bytes: &[u8]) -> Option<(Vec<u8>, Size)> {
    let mut input = Input(bytes);
    let mut kept = input.take(8)?.to_vec();
    let mut size = None;
    loop {
        let whole = input.0;
        let head = input.take(8)?;
        let (length, kind) = (length(&head[..4])?, &head[4..]);
        let body = input.take(length)?;
        input.take(4)?;
        if size.is_none() {
            // The standard puts the header first, and it alone knows the size.
            if kind != b"IHDR" || length != 13 {
                return None;
            }
            size = Some((number(&body[..4]), number(&body[4..8])));
        }
        // An upper case first letter marks a chunk no decoder can do without.
        if kind[0].is_ascii_uppercase() || PNG_KEPT.contains(&kind) {
            kept.extend_from_slice(&whole[..length + 12]);
        }
        if kind == b"IEND" {
            return Some((kept, size?));
        }
    }
}

fn jpeg(bytes: &[u8]) -> Option<(Vec<u8>, Size)> {
    let mut input = Input(bytes);
    let mut kept = input.take(2)?.to_vec();
    let (mut size, mut turned) = (None, false);
    loop {
        if input.byte()? != 0xff {
            return None;
        }
        let mut marker = input.byte()?;
        while marker == 0xff {
            marker = input.byte()?;
        }
        if marker == 0xd9 {
            // What follows the end belongs to no picture, such as the film of a live photo.
            kept.extend([0xff, marker]);
            return Some((kept, size?));
        }
        let head = input.take(2)?;
        let body = input.take(length(head)?.checked_sub(2)?)?;
        match marker {
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                size = Some((number(body.get(3..5)?), number(body.get(1..3)?)));
            }
            0xe1 if !turned => {
                if let Some(orientation) = orientation(body) {
                    kept.extend(orientation_only(orientation));
                    turned = true;
                }
            }
            _ => {}
        }
        if keeps(marker, body) {
            kept.extend([0xff, marker]);
            kept.extend(head);
            kept.extend(body);
        }
        if marker == 0xda {
            let data = scan(input.0)?;
            kept.extend(input.take(data)?);
        }
    }
}

/// Application segments and comments go, except for those that say what the colours mean.
fn keeps(marker: u8, body: &[u8]) -> bool {
    match marker {
        0xe0 => body.starts_with(b"JFIF\0"),
        0xe2 => body.starts_with(b"ICC_PROFILE\0"),
        0xee => body.starts_with(b"Adobe"),
        0xe1..=0xef | 0xfe => false,
        _ => true,
    }
}

/// The length of the compressed data up to the next marker that is none of its own.
fn scan(data: &[u8]) -> Option<usize> {
    let mut pairs = data.windows(2);
    pairs.position(|pair| pair[0] == 0xff && !matches!(pair[1], 0 | 0xd0..=0xd7 | 0xff))
}

/// How a photo was held, from its Exif data: without it a photo taken upright would lie on
/// its side. `None` for one that needs no turning.
fn orientation(body: &[u8]) -> Option<u8> {
    let tiff = body.strip_prefix(b"Exif\0\0")?;
    let read: fn(&[u8]) -> u32 = match tiff.get(..4)? {
        b"MM\0*" => number,
        b"II*\0" => number_le,
        _ => return None,
    };
    let at = |start: usize, length: usize| tiff.get(start..start.checked_add(length)?);
    let table = usize::try_from(read(at(4, 4)?)).ok()?;
    let entries = usize::try_from(read(at(table, 2)?)).ok()?;
    let entry = (0..entries)
        .map_while(|index| at(table.checked_add(2 + index * 12)?, 12))
        .find(|entry| read(&entry[..2]) == 0x0112)?;
    let value = u8::try_from(read(&entry[8..10])).ok()?;
    (2..=8).contains(&value).then_some(value)
}

/// An Exif segment that says nothing but how to turn the picture.
fn orientation_only(value: u8) -> Vec<u8> {
    let mut segment = vec![0xff, 0xe1, 0, 34];
    segment.extend(b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0");
    segment.extend([value, 0, 0, 0, 0, 0, 0]);
    segment
}

/// Bits of the extended header that announce Exif and XMP data.
const WEBP_METADATA: u8 = 0x08 | 0x04;

fn webp(bytes: &[u8]) -> Option<(Vec<u8>, Size)> {
    let mut input = Input(bytes);
    input.take(4)?;
    let length = usize::try_from(number_le(input.take(4)?)).ok()?;
    let mut input = Input(input.take(length)?);
    let mut kept = input.take(4)?.to_vec();
    let mut size = None;
    while !input.0.is_empty() {
        let head = input.take(8)?;
        let (kind, length) = (&head[..4], usize::try_from(number_le(&head[4..])).ok()?);
        let body = input.take(length)?;
        // Some writers forget the last one.
        let padding: &[u8] = if length % 2 == 1 { &[0] } else { &[] };
        input.0 = input.0.get(padding.len()..).unwrap_or_default();
        // The canvas of the extended header counts, not the pictures on it.
        size = size.or(webp_size(kind, body)?);
        if !matches!(
            kind,
            b"VP8 " | b"VP8L" | b"VP8X" | b"ALPH" | b"ANIM" | b"ANMF" | b"ICCP"
        ) {
            continue;
        }
        let start = kept.len() + head.len();
        for part in [head, body, padding] {
            kept.extend(part);
        }
        if kind == b"VP8X" {
            kept[start] &= !WEBP_METADATA;
        }
    }
    let mut file = b"RIFF".to_vec();
    file.extend(u32::try_from(kept.len()).ok()?.to_le_bytes());
    file.extend(kept);
    Some((file, size?))
}

/// The size a chunk states, if it is one that does. `None` for one that is too short to.
fn webp_size(kind: &[u8], body: &[u8]) -> Option<Option<Size>> {
    Some(match kind {
        b"VP8X" => {
            let side = |start: usize| Some(number_le(body.get(start..start + 3)?) + 1);
            Some((side(4)?, side(7)?))
        }
        b"VP8L" => {
            let bits = number_le(body.get(1..5)?);
            Some(((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1))
        }
        b"VP8 " => {
            let side = |start: usize| Some(number_le(body.get(start..start + 2)?) & 0x3fff);
            Some((side(6)?, side(8)?))
        }
        _ => None,
    })
}

/// Keeps the first picture. Not every provider takes an animated GIF, and none looks at more.
fn gif(bytes: &[u8]) -> Option<(Vec<u8>, Size)> {
    let mut input = Input(bytes);
    let head = input.take(13)?;
    let size = (number_le(&head[6..8]), number_le(&head[8..10]));
    let mut kept = head.to_vec();
    kept.extend(input.take(colours(head[10]))?);
    loop {
        match input.byte()? {
            0x21 => {
                let kind = input.byte()?;
                let blocks = sub_blocks(&mut input)?;
                // Says which colour is transparent. Comments and the rest go.
                if kind == 0xf9 {
                    kept.extend([0x21, kind]);
                    kept.extend(blocks);
                }
            }
            0x2c => {
                let picture = input.take(9)?;
                kept.push(0x2c);
                kept.extend(picture);
                kept.extend(input.take(colours(picture[8]))?);
                kept.push(input.byte()?);
                kept.extend(sub_blocks(&mut input)?);
                kept.push(0x3b);
                return Some((kept, size));
            }
            _ => return None,
        }
    }
}

/// The bytes of the colour table a flag byte announces.
fn colours(flags: u8) -> usize {
    if flags & 0x80 == 0 {
        0
    } else {
        3 << ((flags & 7) + 1)
    }
}

/// A row of blocks with their lengths, up to and with the empty one that ends it.
fn sub_blocks<'a>(input: &mut Input<'a>) -> Option<&'a [u8]> {
    let (whole, mut length) = (input.0, 0);
    loop {
        let block = usize::from(input.byte()?);
        input.take(block)?;
        length += block + 1;
        if block == 0 {
            return whole.get(..length);
        }
    }
}
