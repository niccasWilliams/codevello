//! Images in a conversation: how many go along with a request, and what stands in their place
//! once they no longer do.

use crate::events::AttachedFileInfo;
use codevello_core::image::MAX_IMAGES;
use codevello_core::Image;
use codevello_llm::{image_tokens, ChatMessage, MessageRole};
use std::fmt::Write as _;

/// The bytes of all images of a request. Providers take more, a proxy in between may not.
const MAX_REQUEST_BYTES: usize = 20_000_000;
/// Images of the latest messages of the user stay: the talk is most likely still about them.
const RECENT_MESSAGES: usize = 4;
/// Once an image lies this many messages of the user back, the older ones go. Later than they
/// could, and then all together: each time the provider's cache is lost from there on.
const FAR_BACK: usize = 12;

const OLD: &str = "It was left out later to save room; ask for it again if you need it";
const UNSEEN: &str = "You cannot see images, so it was not sent";
const GONE: &str = "It is no longer stored";
pub(crate) const REFUSED: &str = "The endpoint refused it";
pub(crate) const UNWANTED: &str = "The user went on without it";

/// What the user sends: the text with the contents of attached files, and images.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prompt {
    pub text: String,
    pub images: Vec<Image>,
}

impl Prompt {
    /// The text with the images that were found in `attachments`.
    pub fn new(text: String, attachments: &[AttachedFileInfo]) -> Self {
        let images = attachments.iter().filter_map(AttachedFileInfo::image);
        Self {
            text,
            images: images.cloned().collect(),
        }
    }

    /// Puts a note in the place of the images: the user wants to go on without them.
    pub fn leave_out_images(&mut self) {
        let mut message = ChatMessage::from(std::mem::take(self));
        leave_out(&mut message, UNWANTED);
        self.text = message.content;
    }
}

impl From<String> for Prompt {
    fn from(text: String) -> Self {
        Self::new(text, &[])
    }
}

impl From<&str> for Prompt {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl From<Prompt> for ChatMessage {
    fn from(prompt: Prompt) -> Self {
        Self {
            images: prompt.images,
            ..Self::user(prompt.text)
        }
    }
}

/// The model images are for, and whether they reach it.
#[derive(Debug, Clone, Default)]
pub struct Sight {
    pub model: String,
    /// `false` only for a model that is known to see none.
    pub sees: bool,
}

impl Sight {
    /// About how many tokens an image adds to a request.
    pub fn cost(&self, image: &Image) -> usize {
        match image.data() {
            Some(_) if self.sees => image_tokens(&self.model, image),
            _ => 0,
        }
    }

    pub(crate) fn cost_of(&self, messages: &[ChatMessage]) -> usize {
        let images = messages.iter().flat_map(|message| &message.images);
        images.map(|image| self.cost(image)).sum()
    }
}

/// Takes the images out of a message and says so in its text.
pub(crate) fn leave_out(message: &mut ChatMessage, why: &str) {
    for image in std::mem::take(&mut message.images) {
        note(message, &image, why);
    }
}

fn note(message: &mut ChatMessage, image: &Image, why: &str) {
    if !message.content.is_empty() {
        message.content.push_str("\n\n");
    }
    let _ = write!(message.content, "[Image not shown: {image}. {why}.]");
}

/// The history as `sight` can read it: a note for every image that does not reach the model.
pub(crate) fn as_seen(messages: &mut [ChatMessage], sight: &Sight) {
    for message in messages {
        if !sight.sees {
            leave_out(message, UNSEEN);
        }
        for image in std::mem::take(&mut message.images) {
            if image.data().is_some() {
                message.images.push(image);
            } else {
                note(message, &image, GONE);
            }
        }
    }
}

/// Leaves out older images once one lies far back or the request would hold too many with
/// those `coming` next. Returns about how many tokens that saves.
pub(crate) fn drop_old(history: &mut [ChatMessage], coming: &[Image], sight: &Sight) -> usize {
    let bytes = |images: &[Image]| images.iter().map(|image| image.bytes).sum::<usize>();
    let (mut count, mut size) = (coming.len(), bytes(coming));
    let before = sight.cost_of(history);
    let users = |message: &&ChatMessage| message.role == MessageRole::User;
    let with_images = history.iter().rev().filter(users).enumerate();
    let with_images = with_images.filter(|(_, message)| !message.images.is_empty());
    let (mut far_back, mut total, mut total_size) = (false, count, size);
    for (age, message) in with_images {
        far_back |= age >= FAR_BACK;
        total += message.images.len();
        total_size += bytes(&message.images);
    }
    let too_many = total > MAX_IMAGES || total_size > MAX_REQUEST_BYTES;
    if !far_back && !too_many {
        return 0;
    }
    // Half of what fits, so that the next image does not make room anew.
    let part = if too_many { 2 } else { 1 };
    let users = history
        .iter_mut()
        .rev()
        .filter(|m| m.role == MessageRole::User);
    for (age, message) in users.enumerate() {
        count += message.images.len();
        size += bytes(&message.images);
        let fits = count <= MAX_IMAGES / part && size <= MAX_REQUEST_BYTES / part;
        if age >= RECENT_MESSAGES || !fits {
            leave_out(message, OLD);
        }
    }
    before.saturating_sub(sight.cost_of(history))
}

/// Leaves out every image but those of the latest message that has any, because the request
/// is about to become too long. Returns about how many tokens that saves.
pub(crate) fn make_room(history: &mut [ChatMessage], sight: &Sight) -> usize {
    let before = sight.cost_of(history);
    let with_images = history.iter_mut().rev().filter(|m| !m.images.is_empty());
    with_images
        .skip(1)
        .for_each(|message| leave_out(message, OLD));
    before.saturating_sub(sight.cost_of(history))
}

/// Leaves out the images the endpoint has just refused: those sent last, as it took the others
/// before.
pub(crate) fn drop_refused(history: &mut [ChatMessage]) {
    let latest = history.iter_mut().rev().find(|m| !m.images.is_empty());
    if let Some(message) = latest {
        leave_out(message, REFUSED);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn image(name: &str) -> Image {
        let gif = b"GIF89a\xe8\x03\xe8\x03\0\0\0\x2c\0\0\0\0\xe8\x03\xe8\x03\0\x02\x01\0\0\x3b";
        Image::read(gif, Some(name)).unwrap()
    }

    /// A message of the user with `images` images and the answer to it, for each number.
    fn history(images: &[usize]) -> Vec<ChatMessage> {
        let round = |count: &usize| {
            let question = Prompt {
                text: "look".into(),
                images: vec![image("shot.gif"); *count],
            };
            [question.into(), ChatMessage::assistant("I see.")]
        };
        images.iter().flat_map(round).collect()
    }

    fn left(history: &[ChatMessage]) -> Vec<usize> {
        let users = history.iter().step_by(2);
        users.map(|message| message.images.len()).collect()
    }

    fn sight() -> Sight {
        Sight {
            model: "m".into(),
            sees: true,
        }
    }

    #[test]
    fn older_images_go_together_and_not_before_they_have_to() {
        // (images per message, images coming, what is left)
        let cases = [
            (vec![1, 0, 1, 1], 1, vec![1, 0, 1, 1]),
            // Too many: half of what fits is kept, with those that come.
            (vec![3, 3, 2, 2], 1, vec![0, 0, 2, 2]),
            (vec![2, 9], 0, vec![0, 0]),
            (vec![1; 12], 0, [&[0; 8][..], &[1; 4]].concat()),
            (
                [&[1][..], &[0; 11]].concat(),
                0,
                [&[1][..], &[0; 11]].concat(),
            ),
            ([&[1][..], &[0; 12]].concat(), 0, vec![0; 13]),
        ];
        for (images, coming, expected) in cases {
            let mut history = history(&images);
            let coming = vec![image("new.gif"); coming];
            let saved = drop_old(&mut history, &coming, &sight());
            assert_eq!(left(&history), expected, "{images:?}");
            let gone = images.iter().sum::<usize>() - expected.iter().sum::<usize>();
            assert_eq!(saved, gone * 1296);
            assert_eq!(drop_old(&mut history, &coming, &sight()), 0, "settled");
        }
    }

    #[test]
    fn a_note_says_what_was_there() {
        let mut history = history(&[1, 1]);
        assert_eq!(make_room(&mut history, &sight()), 1296);
        assert_eq!(
            history[0].content,
            format!("look\n\n[Image not shown: shot.gif, GIF 1000x1000. {OLD}.]")
        );
        assert_eq!(history[2].images.len(), 1);
        drop_refused(&mut history);
        assert!(history[2].content.contains(REFUSED));
    }

    #[test]
    fn a_model_that_sees_none_is_told_and_a_lost_image_is_named() {
        let mut blind = history(&[1]);
        let nobody = Sight::default();
        assert_eq!(nobody.cost_of(&blind), 0);
        as_seen(&mut blind, &nobody);
        assert!(blind[0].images.is_empty() && blind[0].content.contains(UNSEEN));

        let mut lost = history(&[1]);
        let stored = serde_json::to_value(&lost).unwrap();
        lost = serde_json::from_value(stored).unwrap();
        lost[0].images.push(image("kept.gif"));
        as_seen(&mut lost, &sight());
        assert_eq!(lost[0].images.len(), 1);
        assert!(lost[0].content.contains(GONE), "{}", lost[0].content);
    }
}
