//! Files somebody is editing: what the front end shows may not be on the disk yet.

use async_trait::async_trait;
use codevello_tools::text_on_disk;
use std::borrow::Cow;
use std::io::ErrorKind;
use std::path::Path;

/// The files as the front end has them, for one that is an editor.
#[async_trait]
pub trait OpenFiles: Send + Sync {
    /// The text of the file with what was typed since it was saved, or `None` if the front end
    /// cannot tell. Only asked for files the policy lets the agent read.
    async fn text(&self, path: &Path) -> Option<String>;
}

/// The text of `path` if it differs from the file, that is, if there are unsaved changes. A
/// file that cannot be read as text has none the agent could go by.
pub(crate) async fn unsaved(open: &dyn OpenFiles, path: &Path) -> Option<String> {
    let disk = match text_on_disk(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(_) => return None,
    };
    let text = open.text(path).await?;
    (plain(&text) != plain(&disk)).then_some(text)
}

/// Without what an editor keeps to itself: the mark at the beginning and the kind of line ends.
fn plain(text: &str) -> Cow<'_, str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        text.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Shows(Option<&'static str>);

    #[async_trait]
    impl OpenFiles for Shows {
        async fn text(&self, _path: &Path) -> Option<String> {
            self.0.map(str::to_owned)
        }
    }

    #[tokio::test]
    async fn only_another_text_counts_as_unsaved() {
        let dir = tempfile::tempdir().unwrap();
        let (file, missing) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
        std::fs::write(&file, "\u{feff}one\r\ntwo\r\n").unwrap();
        // (file, what the editor shows, unsaved)
        let cases = [
            (&file, Some("one\r\ntwo\r\n"), false),
            (&file, Some("one\ntwo\n"), false),
            (&file, Some("one\ntwo"), true),
            (&file, Some(""), true),
            (&file, None, false),
            (&missing, Some(""), false),
            (&missing, Some("new"), true),
        ];
        for (path, shown, expected) in cases {
            let found = unsaved(&Shows(shown), path).await;
            assert_eq!(found.is_some(), expected, "{path:?} {shown:?}");
        }
        assert_eq!(unsaved(&Shows(Some("x")), dir.path()).await, None);
    }
}
