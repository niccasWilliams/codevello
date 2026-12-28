//! The images of a conversation, one file each in a directory beside it, named by content.

use super::{SessionError, SessionStore};
use crate::fsutil;
use crate::image::Image;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{fs, io};

const IMAGES_EXTENSION: &str = "images";
/// All images of one conversation. Beyond it the oldest go.
const MAX_CONVERSATION_BYTES: u64 = 64 * 1024 * 1024;
/// The images of all conversations together.
const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;

type StoredImage = (SystemTime, u64, PathBuf);

impl SessionStore {
    fn images_dir(&self, id: &str) -> Result<PathBuf, SessionError> {
        Ok(self.path(id)?.with_extension(IMAGES_EXTENSION))
    }

    /// The file of an image. Its id may come from a file somebody changed.
    fn image_path(&self, id: &str, image: &Image) -> Result<PathBuf, SessionError> {
        let is_hash = image.id.len() == 64 && image.id.bytes().all(|b| b.is_ascii_hexdigit());
        if !is_hash {
            return Err(SessionError::InvalidId);
        }
        let name = format!("{}.{}", image.id, image.format.extension());
        Ok(self.images_dir(id)?.join(name))
    }

    /// Keeps an image of the session `id`, for whoever holds a [`super::SessionClaim`] on it.
    pub fn keep_image(&self, id: &str, image: &Image) -> Result<(), SessionError> {
        let path = self.image_path(id, image)?;
        let dir = self.images_dir(id)?;
        let Some(data) = image.data() else {
            return Ok(());
        };
        let write = || {
            fsutil::private_dir(&self.dir)?;
            fsutil::private_dir(&dir)?;
            fsutil::write_private(&path, data)
        };
        write().map_err(|error| SessionError::Write { path, error })?;
        drop_oldest(files_in(&dir), MAX_CONVERSATION_BYTES);
        drop_oldest(self.all_images(), MAX_TOTAL_BYTES);
        Ok(())
    }

    /// Gives the description of an image its bytes back. `false` if they are gone or not those
    /// it describes.
    pub fn restore_image(&self, id: &str, image: &mut Image) -> bool {
        let bytes = self
            .image_path(id, image)
            .ok()
            .and_then(|path| fs::read(path).ok());
        bytes.is_some_and(|bytes| image.restore(bytes))
    }

    fn all_images(&self) -> Vec<StoredImage> {
        let entries = fs::read_dir(&self.dir).into_iter().flatten().flatten();
        let dirs = entries.map(|entry| entry.path());
        dirs.filter(|dir| {
            dir.extension()
                .is_some_and(|ending| ending == IMAGES_EXTENSION)
        })
        .flat_map(|dir| files_in(&dir))
        .collect()
    }

    /// Removes every image kept for the session `id`.
    pub(super) fn delete_images(&self, id: &str) -> Result<(), SessionError> {
        let path = self.images_dir(id)?;
        match fs::remove_dir_all(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(SessionError::Write { path, error })
            }
            _ => Ok(()),
        }
    }
}

fn files_in(dir: &Path) -> Vec<StoredImage> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let files = entries.filter_map(|entry| {
        let file = entry.metadata().ok()?;
        Some((file.modified().ok()?, file.len(), entry.path()))
    });
    files.collect()
}

fn drop_oldest(mut files: Vec<StoredImage>, limit: u64) {
    files.sort_unstable();
    let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
    for (_, size, path) in files {
        if total <= limit {
            break;
        }
        // One that cannot be removed is no reason to fail the image that was kept.
        if fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SavedMessage, SecretRedactor, SessionRecord, ROLE_USER};

    fn image(comment: u8) -> Image {
        let gif = b"GIF89a\x28\0\x1e\0\0\0\0\x2c\0\0\0\0\x28\0\x1e\0\0\x02\x01";
        let file = [&gif[..], &[comment, 0, 0x3b]].concat();
        Image::read(&file, Some("shot.gif")).unwrap()
    }

    fn described(image: &Image) -> Image {
        serde_json::from_value(serde_json::to_value(image).unwrap()).unwrap()
    }

    #[test]
    fn an_image_is_kept_beside_the_conversation_and_goes_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = dir.path().join("sessions");
        let store = SessionStore::new(sessions.clone(), SecretRedactor::new());
        let mut record = SessionRecord::new("/ws".into(), "demo".into(), "model".into());
        let mut message = SavedMessage::new(ROLE_USER, "look");
        message.images = vec![image(1)];
        record.messages.push(message);
        record.history = Some(serde_json::json!([image(1)]));
        store.save(&record).unwrap();
        store.keep_image(&record.id, &image(1)).unwrap();

        let loaded = store.load(&record.id, "/ws".as_ref()).unwrap();
        let mut found = loaded.messages[0].images[0].clone();
        assert!(found.data().is_none(), "the record only describes it");
        assert!(store.restore_image(&record.id, &mut found));
        assert_eq!(found, image(1));
        assert_eq!(loaded.history.unwrap()[0]["id"], image(1).id);
        let path = store.image_path(&record.id, &found).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(path.parent().unwrap()), 0o700);
        }

        fs::write(&path, "something else").unwrap();
        assert!(!store.restore_image(&record.id, &mut described(&found)));
        store.delete(&record.id).unwrap();
        assert!(!store.restore_image(&record.id, &mut described(&found)));
        assert_eq!(fs::read_dir(sessions).unwrap().count(), 0);
    }

    #[test]
    fn an_id_from_a_changed_file_leads_nowhere_else() {
        let store = SessionStore::new("/nowhere".into(), SecretRedactor::new());
        let mut image = image(1);
        image.id = "../../secret".into();
        assert!(!store.restore_image("chat", &mut image));
        assert!(matches!(
            store.keep_image("chat", &image),
            Err(SessionError::InvalidId)
        ));
    }

    #[test]
    fn the_oldest_make_room() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path().into(), SecretRedactor::new());
        let images = [image(1), image(2), image(3)];
        for (age, (chat, image)) in (0..).zip(["a", "b", "b"].into_iter().zip(&images)) {
            store.keep_image(chat, image).unwrap();
            let path = store.image_path(chat, image).unwrap();
            let file = fs::File::options().write(true).open(path).unwrap();
            let age = std::time::Duration::from_secs((3 - age) * 60);
            file.set_modified(SystemTime::now() - age).unwrap();
        }
        let size = u64::try_from(images[0].bytes).unwrap();
        drop_oldest(store.all_images(), 2 * size);
        assert!(!store.restore_image("a", &mut described(&images[0])));
        assert!(store.restore_image("b", &mut described(&images[1])));
        assert!(store.restore_image("b", &mut described(&images[2])));
    }
}
