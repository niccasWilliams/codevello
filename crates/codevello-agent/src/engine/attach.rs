//! Files and texts the user hands over: attached in an editor or named as `@path`.

use super::AgentEngine;
use crate::prompt::attached_file;
use crate::AttachedFileInfo;
use codevello_core::{image, Image, ImageError, ImageFormat, PolicyEngine};
use codevello_tools::read_bytes;
use std::path::{Path, PathBuf};

/// The most of a file that is looked at, for a text as well as for an image before its
/// metadata is left out.
pub const MAX_HANDED_OVER_BYTES: u64 = 8 * 1024 * 1024;

const PROTECTED: &str = "this file is protected because it may hold credentials, so it is not \
    sent to the model. Copy the lines you want to share into the message";

/// A file the user attached by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandedOver {
    /// The file itself, links followed.
    pub path: PathBuf,
    /// What to call it: its path in the project, or only its name if it lies elsewhere.
    pub shown: String,
    /// Whether the agent can read on in it by itself.
    pub in_project: bool,
}

impl AgentEngine {
    /// Decides about one file the user attached by hand, which may lie outside the project.
    /// Nothing else follows from it: the policy keeps the agent out of there as before. A
    /// protected file is refused, whether by its own name or that of a link to it.
    pub async fn hand_over(&self, path: &Path) -> Result<HandedOver, String> {
        if !path.is_absolute() {
            return Err("its address names no file on this machine".to_owned());
        }
        let policy = self.policy.read().await;
        let real = dunce::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        if policy.is_protected_file(path) || policy.is_protected_file(&real) {
            return Err(PROTECTED.to_owned());
        }
        let inside = policy.display_path(&real);
        let name = real.file_name().unwrap_or(real.as_os_str());
        Ok(HandedOver {
            in_project: inside.is_some(),
            shown: inside
                .unwrap_or_else(|| format!("{} (outside the project)", name.to_string_lossy())),
            path: real,
        })
    }

    /// Whether a text may be sent that has a name and no file.
    pub async fn may_send_text_named(&self, name: &str) -> Result<(), String> {
        let policy = self.policy.read().await;
        let as_file = policy.workspace_root().join(name);
        if policy.is_protected_file(&as_file) {
            return Err(PROTECTED.to_owned());
        }
        Ok(())
    }

    /// The content of a file from [`Self::hand_over`].
    pub fn read_handed_over(&self, file: &HandedOver) -> Result<Vec<u8>, String> {
        read_bytes(&file.path, MAX_HANDED_OVER_BYTES).map_err(|error| error.to_string())
    }

    /// The block that shows the model a text, without credentials and cut in the middle if
    /// its length is beyond all measure.
    pub fn attachment(&self, shown: &str, text: &str) -> String {
        attached_file(shown, &self.releasable(text))
    }
}

/// The image at `path` in the project; `None` if there is no readable one.
pub(super) fn mentioned_image(
    policy: &PolicyEngine,
    path: &str,
) -> Option<Result<Image, ImageError>> {
    let file = policy.resolve_path(Path::new(path)).ok()?;
    if policy.is_protected_file(&file) {
        return None;
    }
    let bytes = read_bytes(&file, MAX_HANDED_OVER_BYTES).ok()?;
    ImageFormat::of(&bytes)?;
    Some(Image::read(&bytes, Some(path)))
}

/// Leaves out images that cannot be read or are too many, and says why, one sentence each.
pub fn sift_images(attachments: Vec<AttachedFileInfo>) -> (Vec<AttachedFileInfo>, Vec<String>) {
    let (mut images, mut kept, mut problems) = (Vec::new(), Vec::new(), Vec::new());
    for file in attachments {
        let problem = match &file.image {
            None => None,
            Some(Err(error)) => Some(error.to_string()),
            Some(Ok(image)) => {
                let problem = too_many_images(&images, image);
                images.push(image.clone());
                problem
            }
        };
        match problem {
            None => kept.push(file),
            Some(why) => problems.push(format!("{}: {why}", file.path)),
        }
    }
    (kept, problems)
}

/// Why no more images fit into a message that has `images` already.
pub fn too_many_images(images: &[Image], next: &Image) -> Option<String> {
    let bytes = images.iter().chain([next]).map(|image| image.bytes);
    if images.len() >= image::MAX_IMAGES {
        let most = image::MAX_IMAGES;
        return Some(format!("a message can have {most} images"));
    }
    (bytes.sum::<usize>() > image::MAX_MESSAGE_IMAGE_BYTES).then(|| {
        let most = image::MAX_MESSAGE_IMAGE_BYTES / 1_000;
        format!("the images of a message can have {most} KB together; scale them down")
    })
}
