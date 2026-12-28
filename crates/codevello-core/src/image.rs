//! Images a user hands to the model: recognised by their content, measured from their header
//! and freed of what they say about where and with what they were made.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::sync::Arc;

mod clean;

/// The bytes of one image. In base64 that is 5 MB, the least any provider takes: Anthropic
/// models on Amazon Bedrock. The Anthropic API itself takes 10 MB, Azure `OpenAI` 20 MB.
pub const MAX_IMAGE_BYTES: usize = 3_750_000;
/// The longest side in pixels, a limit of the Anthropic API.
pub const MAX_IMAGE_SIDE: u32 = 8_000;
/// More pixels than this are scaled down by nearly every model, so they only cost time.
pub const SUGGESTED_IMAGE_SIDE: u32 = 2_048;
/// The images of one request with all its history, a limit of chat models at Azure `OpenAI`.
/// Therefore also the most one message can bring.
pub const MAX_IMAGES: usize = 10;
/// The images of one message together, so that they fit into one message of the protocol.
pub const MAX_MESSAGE_IMAGE_BYTES: usize = 5_500_000;

const MAX_NAME_CHARS: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    Png,
    Jpeg,
    Webp,
    Gif,
}

impl ImageFormat {
    /// What the content is, whatever its name or its sender claims.
    pub fn of(bytes: &[u8]) -> Option<Self> {
        match bytes {
            [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some(Self::Png),
            [0xff, 0xd8, 0xff, ..] => Some(Self::Jpeg),
            [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(Self::Webp),
            [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(Self::Gif),
            _ => None,
        }
    }

    pub fn media_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
        }
    }

    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Gif => "gif",
        }
    }
}

impl fmt::Display for ImageFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Webp => "WebP",
            Self::Gif => "GIF",
        })
    }
}

/// Why an image cannot be attached, in words for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ImageError {
    #[error("this is not a PNG, JPEG, WebP or GIF image")]
    Unrecognised,
    #[error("the image file is damaged or incomplete")]
    Damaged,
    #[error(
        "the image has {} KB and the limit is {} KB; scale it down or save it as JPEG",
        .0.div_ceil(1_000),
        MAX_IMAGE_BYTES / 1_000
    )]
    TooManyBytes(usize),
    #[error(
        "the image measures {width}x{height} pixels and the limit is {MAX_IMAGE_SIDE} on each \
         side; scale it down"
    )]
    TooManyPixels { width: u32, height: u32 },
}

/// An image without its metadata. Serialised it is only described: the bytes are kept beside a
/// saved conversation, see [`crate::SessionStore::keep_image`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    /// The SHA-256 of the bytes in lower case hexadecimal.
    pub id: String,
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip)]
    data: Option<Arc<[u8]>>,
}

/// Never the content, which has no place in a log.
impl fmt::Debug for Image {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Image({self}, {} bytes)", self.bytes)
    }
}

/// As the model and the user read of it where the image itself is not shown.
impl fmt::Display for Image {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = self.name.as_deref().unwrap_or("image");
        let (format, width, height) = (self.format, self.width, self.height);
        write!(f, "{name}, {format} {width}x{height}")
    }
}

impl Image {
    /// Takes `bytes` as an image: recognises, cleans and measures it. An animation is reduced
    /// to its first picture where the format allows it, as models see no more of it anyway.
    pub fn read(bytes: &[u8], name: Option<&str>) -> Result<Self, ImageError> {
        let format = ImageFormat::of(bytes).ok_or(ImageError::Unrecognised)?;
        let (data, (width, height)) = clean::clean(format, bytes).ok_or(ImageError::Damaged)?;
        if width == 0 || height == 0 {
            return Err(ImageError::Damaged);
        }
        if width.max(height) > MAX_IMAGE_SIDE {
            return Err(ImageError::TooManyPixels { width, height });
        }
        if data.len() > MAX_IMAGE_BYTES {
            return Err(ImageError::TooManyBytes(data.len()));
        }
        Ok(Self {
            id: fingerprint(&data),
            format,
            width,
            height,
            bytes: data.len(),
            name: name.and_then(plain_name),
            data: Some(data.into()),
        })
    }

    /// The bytes, unless this is only the description from a saved conversation.
    pub fn data(&self) -> Option<&[u8]> {
        self.data.as_deref()
    }

    /// Gives a description its bytes back. Others than those it describes are not taken.
    pub fn restore(&mut self, bytes: Vec<u8>) -> bool {
        let matches = fingerprint(&bytes) == self.id;
        if matches {
            self.data = Some(bytes.into());
        }
        matches
    }
}

fn fingerprint(bytes: &[u8]) -> String {
    use fmt::Write;
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// A name to show and to tell the model: one line, no brackets that would end a note early.
fn plain_name(name: &str) -> Option<String> {
    let last = name.rsplit(['/', '\\']).next()?;
    let kept = last
        .chars()
        .filter(|c| !c.is_control() && !"[]<>\"".contains(*c));
    let name: String = kept.take(MAX_NAME_CHARS).collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(test)]
mod tests;
