use super::*;

const PLACE: &[u8] = b"52.5163 N 13.3777 E";

fn chunk(kind: &[u8], body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len()).unwrap().to_be_bytes();
    [&length, kind, body, &[0; 4]].concat()
}

fn png(width: u32, height: u32, extra: &[u8]) -> Vec<u8> {
    let header = [
        &width.to_be_bytes()[..],
        &height.to_be_bytes(),
        &[8, 2, 0, 0, 0],
    ]
    .concat();
    let parts = [
        b"\x89PNG\r\n\x1a\n".to_vec(),
        chunk(b"IHDR", &header),
        extra.to_vec(),
        chunk(b"IDAT", b"pixels"),
        chunk(b"IEND", b""),
    ];
    parts.concat()
}

fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
    let length = u16::try_from(body.len() + 2).unwrap().to_be_bytes();
    [&[0xff, marker], &length[..], body].concat()
}

/// A progressive one: tables and a second scan follow the first.
fn jpeg(extra: &[u8]) -> Vec<u8> {
    let parts = [
        vec![0xff, 0xd8],
        segment(0xe0, b"JFIF\0\x01\x02\0\0\x01\0\x01\0\0"),
        extra.to_vec(),
        segment(0xc2, &[8, 0, 30, 0, 40, 1, 1, 0x11, 0]),
        segment(0xda, &[1, 1, 0, 0, 0, 0]),
        vec![1, 0xff, 0, 2, 0xff, 0xd0, 3],
        segment(0xc4, b"table"),
        segment(0xda, &[1, 1, 0, 0, 0, 0]),
        vec![4, 0xff, 0xd9],
    ];
    parts.concat()
}

/// Exif data in either byte order with the orientation and a place behind it.
fn exif(little: bool, orientation: u8) -> Vec<u8> {
    let order: &[u8] = if little { b"II*\0" } else { b"MM\0*" };
    let word = |value: u8| if little { [value, 0] } else { [0, value] };
    let long = |value: u8| {
        if little {
            [value, 0, 0, 0]
        } else {
            [0, 0, 0, value]
        }
    };
    let tag = if little { [0x12, 1] } else { [1, 0x12] };
    let value = [word(orientation), [0, 0]].concat();
    let parts: [&[u8]; 10] = [
        b"Exif\0\0",
        order,
        &long(8),
        &word(1),
        &tag,
        &word(3),
        &long(1),
        &value,
        &long(0),
        PLACE,
    ];
    parts.concat()
}

fn riff(chunks: &[(&[u8], Vec<u8>)]) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    for (kind, content) in chunks {
        body.extend(*kind);
        body.extend(u32::try_from(content.len()).unwrap().to_le_bytes());
        body.extend(content);
        body.resize(body.len().next_multiple_of(2), 0);
    }
    let length = u32::try_from(body.len()).unwrap().to_le_bytes();
    [b"RIFF", &length[..], &body].concat()
}

fn gif(extra: &[u8]) -> Vec<u8> {
    let frame: &[u8] = &[0x2c, 0, 0, 0, 0, 40, 0, 30, 0, 0, 2, 2, 0x4c, 1, 0];
    let head: &[u8] = b"GIF89a\x28\0\x1e\0\x80\0\0abcdef";
    [head, extra, frame, frame, &[0x3b]].concat()
}

fn holds(image: &Image, needle: &[u8]) -> bool {
    let data = image.data().unwrap();
    data.windows(needle.len()).any(|part| part == needle)
}

#[test]
fn every_format_is_recognised_and_measured() {
    let lossless = (39u32 + (29 << 14)).to_le_bytes();
    let files = [
        (ImageFormat::Png, png(40, 30, b"")),
        (ImageFormat::Jpeg, jpeg(b"")),
        (ImageFormat::Gif, gif(b"")),
        (
            ImageFormat::Webp,
            riff(&[(b"VP8 ", vec![0, 0, 0, 0x9d, 1, 0x2a, 40, 0, 30, 0])]),
        ),
        (
            ImageFormat::Webp,
            riff(&[(b"VP8L", [&[0x2f], &lossless[..]].concat())]),
        ),
    ];
    for (format, file) in files {
        let image = Image::read(&file, Some("C:\\shots\\one.txt")).unwrap();
        assert_eq!(
            (image.format, image.width, image.height),
            (format, 40, 30),
            "{image:?}"
        );
        assert_eq!(image.bytes, image.data().unwrap().len());
        assert_eq!(image.name.as_deref(), Some("one.txt"));
        // Cleaned once, nothing is left to clean: what is read back keeps its hash.
        assert_eq!(
            Image::read(image.data().unwrap(), None).unwrap().id,
            image.id
        );
    }
}

#[test]
fn places_and_comments_are_left_out_and_colours_stay() {
    let extra = [
        chunk(b"tEXt", PLACE),
        chunk(b"eXIf", PLACE),
        chunk(b"iTXt", PLACE),
        chunk(b"sRGB", b"\0"),
        chunk(b"fdAT", PLACE),
    ];
    let file = [png(40, 30, &extra.concat()), PLACE.to_vec()].concat();
    let image = Image::read(&file, None).unwrap();
    assert_eq!(image.data().unwrap(), png(40, 30, &chunk(b"sRGB", b"\0")));

    let icc = segment(0xe2, b"ICC_PROFILE\0colours");
    let extra = [
        segment(0xe1, &[b"http://ns.adobe.com/xap/1.0/\0", PLACE].concat()),
        segment(0xed, PLACE),
        segment(0xe2, &[b"MPF\0", PLACE].concat()),
        icc.clone(),
        segment(0xfe, PLACE),
    ];
    let file = [jpeg(&extra.concat()), PLACE.to_vec()].concat();
    let image = Image::read(&file, None).unwrap();
    assert_eq!(image.data().unwrap(), jpeg(&icc));

    let extended = |flags| vec![flags, 0, 0, 0, 39, 0, 0, 29, 0, 0];
    let picture = (&b"VP8L"[..], vec![0x2f, 0, 0, 0, 0]);
    let file = riff(&[
        (b"VP8X", extended(0x1c)),
        picture.clone(),
        (b"EXIF", PLACE.to_vec()),
        (b"XMP ", PLACE.to_vec()),
    ]);
    let image = Image::read(&file, None).unwrap();
    assert_eq!((image.width, image.height), (40, 30));
    assert_eq!(
        image.data().unwrap(),
        riff(&[(b"VP8X", extended(0x10)), picture])
    );

    let comment = [&[0x21, 0xfe, 19], PLACE, &[0]].concat();
    let transparent = [0x21, 0xf9, 4, 1, 0, 0, 0, 0];
    let file = gif(&[&comment[..], &transparent].concat());
    let image = Image::read(&file, None).unwrap();
    assert!(!holds(&image, PLACE) && holds(&image, &transparent));
    let pictures = image.data().unwrap().iter().filter(|byte| **byte == 0x2c);
    assert_eq!(pictures.count(), 1, "only the first picture is left");
}

#[test]
fn a_photo_keeps_the_way_it_was_held_and_nothing_else() {
    for little in [true, false] {
        let photo = jpeg(&segment(0xe1, &exif(little, 6)));
        let image = Image::read(&photo, None).unwrap();
        assert!(!holds(&image, PLACE));
        assert_eq!(
            image.data().unwrap(),
            jpeg(&segment(0xe1, &{
                let mut minimal = exif(false, 6);
                minimal.truncate(minimal.len() - PLACE.len());
                minimal
            }))
        );
        let again = Image::read(image.data().unwrap(), None).unwrap();
        assert_eq!(again.id, image.id);

        let upright = jpeg(&segment(0xe1, &exif(little, 1)));
        let image = Image::read(&upright, None).unwrap();
        assert_eq!(image.data().unwrap(), jpeg(b""));
    }
}

#[test]
fn what_is_no_image_or_a_damaged_one_is_refused() {
    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
    for file in [&svg[..], b"", b"%PDF-1.7", b"RIFF\0\0\0\0WAVE"] {
        assert_eq!(
            Image::read(file, Some("a.png")),
            Err(ImageError::Unrecognised)
        );
    }
    let webp = riff(&[(b"VP8X", vec![0, 0, 0, 0, 39, 0, 0, 29, 0, 0])]);
    for whole in [
        png(40, 30, b""),
        jpeg(&segment(0xe1, &exif(true, 6))),
        gif(b""),
        webp,
    ] {
        for end in 12..whole.len() {
            // Nothing may panic, whatever is missing; a GIF is whole after its first picture.
            let read = Image::read(&whole[..end], None);
            assert!(
                read.is_err() || whole.starts_with(b"GIF"),
                "{end}: {read:?}"
            );
        }
    }
    assert_eq!(
        Image::read(&png(0, 30, b""), None),
        Err(ImageError::Damaged)
    );
}

#[test]
fn too_large_images_are_refused_with_the_limit() {
    let error = Image::read(&png(8001, 30, b""), None).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the image measures 8001x30 pixels and the limit is 8000 on each side; scale it down"
    );
    let heavy = png(40, 30, &chunk(b"IDAT", &vec![0; MAX_IMAGE_BYTES]));
    let error = Image::read(&heavy, None).unwrap_err().to_string();
    let said = "the image has 3751 KB and the limit is 3750 KB";
    assert!(error.starts_with(said), "{error}");
}

#[test]
fn neither_logs_nor_saved_conversations_hold_the_content() {
    let image = Image::read(&png(40, 30, b""), Some("one\n[x].png")).unwrap();
    assert_eq!(image.to_string(), "onex.png, PNG 40x30");
    assert!(!format!("{image:?}").contains("112"));
    let saved = serde_json::to_value(&image).unwrap();
    let mut fields: Vec<&String> = saved.as_object().unwrap().keys().collect();
    fields.sort();
    assert_eq!(fields, ["bytes", "format", "height", "id", "name", "width"]);

    let mut read: Image = serde_json::from_value(saved).unwrap();
    assert!(read.data().is_none());
    assert!(!read.restore(b"other".to_vec()) && read.data().is_none());
    assert!(read.restore(image.data().unwrap().to_vec()));
    assert_eq!(read, image);
}
