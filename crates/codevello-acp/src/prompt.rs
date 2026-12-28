//! A prompt as the editor sends it, turned into the one text a turn starts with.

use crate::protocol::{ContentBlock, EmbeddedResource};
use codevello_agent::AgentEngine;
use std::path::{Path, PathBuf};
use url::Url;

/// The text of a turn, and what of the editor's attachments did not make it into it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Assembled {
    pub text: String,
    /// The part of it the user wrote, without the contents of files.
    pub written: String,
    /// The addresses of what the editor attached.
    pub attached: Vec<String>,
    /// One sentence per attachment that was left out, for the user.
    pub refused: Vec<String>,
}

/// Joins the blocks of a prompt. Text is taken as it is, `@path` mentions included. A linked
/// file becomes such a mention, so the agent reads it under its policy. Text the editor read
/// itself, an open buffer or a selection, is attached only for a file the agent may read.
pub(crate) async fn assemble(
    engine: &AgentEngine,
    root: &Path,
    blocks: Vec<ContentBlock>,
) -> Assembled {
    let mut written = Vec::new();
    let mut supplied = Vec::new();
    let mut attached = Vec::new();
    let mut refused = Vec::new();
    for block in blocks {
        match block {
            ContentBlock::Text { text } => written.push(text),
            ContentBlock::ResourceLink { uri } => written.push(link(root, &uri)),
            ContentBlock::Resource { resource } => match attach(engine, &resource).await {
                Ok(block) => {
                    supplied.push(block);
                    attached.push(resource.uri);
                }
                Err(reason) => refused.push(format!("{}: {reason}", shown(&resource.uri))),
            },
            ContentBlock::Unsupported => {
                refused.push("An attachment of a kind this agent does not read.".to_owned());
            }
        }
    }
    let written = written.join("\n\n");
    let (mut text, _) = engine.resolve_mentions(&written).await;
    for block in supplied {
        text.push_str("\n\n");
        text.push_str(&block);
    }
    Assembled {
        text,
        written,
        attached,
        refused,
    }
}

/// A linked file as the user would have written it: `@path` inside the workspace, where a
/// mention can name it, and its plain address anywhere else, for the model to ask about.
fn link(root: &Path, uri: &str) -> String {
    let relative = file_path(uri).and_then(|(path, _)| {
        // The root is resolved, so the editor's spelling of the path has to be as well.
        let path = dunce::canonicalize(&path).unwrap_or(path);
        let relative = path
            .strip_prefix(root)
            .ok()?
            .to_string_lossy()
            .replace('\\', "/");
        (!relative.is_empty() && !relative.contains(char::is_whitespace)).then_some(relative)
    });
    relative.map_or_else(|| format!("(linked: {uri})"), |path| format!("@{path}"))
}

async fn attach(engine: &AgentEngine, resource: &EmbeddedResource) -> Result<String, String> {
    let Some(text) = &resource.text else {
        return Err("only text can be attached".to_owned());
    };
    let Some((path, lines)) = file_path(&resource.uri) else {
        return Err("not a file on this machine".to_owned());
    };
    engine
        .attach_supplied(&path.to_string_lossy(), lines, text)
        .await
}

/// The file a `file:` address names, with the lines its `#L3-L9` fragment selects.
fn file_path(uri: &str) -> Option<(PathBuf, Option<(usize, usize)>)> {
    let url = Url::parse(uri).ok().filter(|url| url.scheme() == "file")?;
    let lines = url.fragment().and_then(line_range);
    Some((url.to_file_path().ok()?, lines))
}

/// `L3-L9` or `L3` as first and last line.
fn line_range(fragment: &str) -> Option<(usize, usize)> {
    let (first, last) = fragment.split_once('-').unwrap_or((fragment, fragment));
    let line = |part: &str| part.strip_prefix('L')?.parse::<usize>().ok();
    Some((line(first)?, line(last)?)).filter(|(first, last)| first <= last)
}

/// An address for a message to the user: its file name where it has one.
pub(crate) fn shown(uri: &str) -> String {
    let name =
        file_path(uri).and_then(|(path, _)| Some(path.file_name()?.to_string_lossy().into_owned()));
    name.unwrap_or_else(|| uri.chars().take(80).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fragment_names_lines_only_in_the_form_the_editor_writes() {
        // (fragment, lines)
        let cases = [
            ("L3-L9", Some((3, 9))),
            ("L7", Some((7, 7))),
            ("L9-L3", None),
            ("3-9", None),
            ("L3-9", None),
            ("\" onload=\"x", None),
            ("", None),
        ];
        for (fragment, lines) in cases {
            assert_eq!(line_range(fragment), lines, "{fragment}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_becomes_a_mention_only_where_a_mention_can_name_the_file() {
        let root = Path::new("/work/app");
        // (address, as written into the prompt)
        let cases = [
            ("file:///work/app/src/main.rs", "@src/main.rs"),
            (
                "file:///work/app/docs/My%20Notes.md",
                "(linked: file:///work/app/docs/My%20Notes.md)",
            ),
            ("file:///etc/hosts", "(linked: file:///etc/hosts)"),
            ("file:///work/app", "(linked: file:///work/app)"),
            ("https://example.com/a", "(linked: https://example.com/a)"),
        ];
        for (uri, written) in cases {
            assert_eq!(link(root, uri), written, "{uri}");
        }
    }

    /// VS Code writes the drive in lower case and its colon encoded.
    #[cfg(windows)]
    #[test]
    fn an_address_of_a_windows_editor_finds_the_file_in_the_workspace() {
        let root = Path::new(r"C:\work\app");
        let uri = "file:///c%3A/work/app/src/main.rs";
        assert_eq!(link(root, uri), "@src/main.rs");
    }
}
