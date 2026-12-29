//! A prompt as the editor sends it, turned into what a turn starts with: one text and images.

use crate::attach::{fit, lines_of, Content, Source, MAX_PROMPT_CHARS};
use crate::protocol::{ContentBlock, EmbeddedResource};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use codevello_agent::{too_many_images, AgentEngine, HandedOver, Prompt};
use codevello_core::Image;
use std::path::{Path, PathBuf};
use url::Url;

const MAX_NAME_CHARS: usize = 80;

/// What a turn starts with, and what of the editor's attachments did not make it into it.
#[derive(Debug, Default)]
pub(crate) struct Assembled {
    pub prompt: Prompt,
    /// The part of the text the user wrote, without the contents of files.
    pub written: String,
    /// The addresses of what the editor attached.
    pub attached: Vec<String>,
    /// One sentence per attachment that was left out, for the user.
    pub refused: Vec<String>,
    /// One sentence per attachment that went along in part.
    pub shortened: Vec<String>,
    /// What the contents of files come to, in characters.
    supplied: Vec<String>,
}

/// Joins the blocks of a prompt. Text is taken as it is, `@path` mentions included. A linked
/// file becomes such a mention, so the agent reads it under its policy. Text the editor read
/// itself, an open buffer or a selection, is attached only for a file the agent may read.
///
/// What the user attached by hand is read here, wherever it lies, unless it is protected:
/// this one file, this once.
pub(crate) async fn assemble(
    engine: &AgentEngine,
    root: &Path,
    blocks: &[ContentBlock],
) -> Assembled {
    let mut assembled = Assembled::default();
    let mut written = Vec::new();
    for block in blocks {
        let (name, taken) = match block {
            ContentBlock::Text { text } => {
                written.push(text.clone());
                continue;
            }
            ContentBlock::ResourceLink { uri, meta } if !meta.by_hand() => {
                written.push(link(root, uri));
                continue;
            }
            ContentBlock::ResourceLink { uri, .. } => {
                (shown(uri), assembled.file(engine, uri).await)
            }
            ContentBlock::Resource { resource, meta } => {
                let taken = assembled.supplied(engine, resource, meta.by_hand());
                (shown(&resource.uri), taken.await)
            }
            ContentBlock::Image { data, uri, .. } => {
                let name = uri.as_deref().map(shown);
                let taken = decoded(data).and_then(|bytes| {
                    // The type is left aside: what counts is the content.
                    assembled.image(&bytes, name.as_deref())
                });
                (name.unwrap_or_else(|| "Image".to_owned()), taken)
            }
            ContentBlock::Unsupported => {
                let what = "An attachment of a kind this agent does not read.";
                assembled.refused.push(what.to_owned());
                continue;
            }
        };
        if let Err(why) = taken {
            assembled.refused.push(format!("{name}: {why}."));
        }
    }
    assembled.written = written.join("\n\n");
    let (mut text, mentioned) = engine.resolve_mentions(&assembled.written).await;
    for file in mentioned {
        let taken = match file.image {
            Some(Ok(image)) => assembled.add(image),
            Some(Err(error)) => Err(error.to_string()),
            None => Ok(()),
        };
        if let Err(why) = taken {
            assembled.refused.push(format!("{}: {why}.", file.path));
        }
    }
    for block in std::mem::take(&mut assembled.supplied) {
        text.push_str("\n\n");
        text.push_str(&block);
    }
    assembled.prompt.text = text;
    assembled
}

fn decoded(data: &str) -> Result<Vec<u8>, String> {
    STANDARD
        .decode(data)
        .map_err(|_| "its data is not valid Base64".to_owned())
}

/// Which file or text it is that is attached.
struct Named<'a> {
    uri: &'a str,
    /// What the model reads as its name.
    shown: String,
    lines: Option<(usize, usize)>,
    readable: bool,
}

impl<'a> Named<'a> {
    fn file(uri: &'a str, file: &HandedOver, lines: Option<(usize, usize)>) -> Self {
        Self {
            uri,
            shown: file.shown.clone(),
            lines,
            readable: file.in_project,
        }
    }
}

impl Assembled {
    /// Takes along the file at `uri`, which the user attached by hand.
    async fn file(&mut self, engine: &AgentEngine, uri: &str) -> Result<(), String> {
        let not_here = || "it is not a file on this machine".to_owned();
        let (path, lines) = file_path(uri).ok_or_else(not_here)?;
        let file = engine.hand_over(&path).await?;
        // What the editor shows may differ from what is saved.
        let open = if file.in_project {
            engine.unsaved_text(&file.path.to_string_lossy()).await
        } else {
            None
        };
        let named = Named::file(uri, &file, lines);
        if let Some(text) = open {
            return self.text(engine, named, cut_out(text, lines));
        }
        let bytes = engine.read_handed_over(&file)?;
        match Content::of(&bytes) {
            Content::Image => self.image(&bytes, Some(&shown(uri))),
            Content::Text(text) => self.text(engine, named, cut_out(text, lines)),
            Content::Unreadable(why) => Err(why.to_owned()),
        }
    }

    /// Takes along what the editor sent the content of: a file, or something without one, as
    /// a pasted text or a file dropped from another program.
    async fn supplied(
        &mut self,
        engine: &AgentEngine,
        resource: &EmbeddedResource,
        by_hand: bool,
    ) -> Result<(), String> {
        let uri = resource.uri.as_str();
        let content = match (&resource.text, &resource.blob) {
            (Some(text), _) => Content::Text(text.clone()),
            (None, Some(data)) => {
                let bytes = decoded(data)?;
                match Content::of(&bytes) {
                    Content::Image => return self.image(&bytes, Some(&shown(uri))),
                    content => content,
                }
            }
            (None, None) => return Err("it came without content".to_owned()),
        };
        let text = match content {
            Content::Unreadable(why) => return Err(why.to_owned()),
            Content::Image => String::new(),
            Content::Text(text) => text,
        };
        let named = match file_path(uri) {
            Some((path, lines)) if by_hand => {
                Named::file(uri, &engine.hand_over(&path).await?, lines)
            }
            Some((path, lines)) => {
                let block = engine
                    .attach_supplied(&path.to_string_lossy(), lines, &text)
                    .await?;
                self.take(uri, block);
                return Ok(());
            }
            None => {
                let name = shown(uri);
                engine.may_send_text_named(&name).await?;
                Named {
                    uri,
                    shown: name,
                    lines: None,
                    readable: false,
                }
            }
        };
        self.text(engine, named, text)
    }

    fn text(&mut self, engine: &AgentEngine, named: Named, text: String) -> Result<(), String> {
        let used: usize = self.supplied.iter().map(|text| text.chars().count()).sum();
        let source = Source {
            name: &shown(named.uri),
            first_line: named.lines.map_or(1, |(first, _)| first),
            readable: named.readable,
        };
        let full = || format!("the files of a message can have {MAX_PROMPT_CHARS} characters");
        let fitted = fit(source, text, MAX_PROMPT_CHARS.saturating_sub(used)).ok_or_else(full)?;
        if let Some(cut) = fitted.cut {
            self.shortened.push(format!("{}: {cut}", source.name));
        }
        let mut shown = named.shown;
        if let Some((first, last)) = named.lines {
            shown = format!("{shown}#L{first}-L{last}");
        }
        self.take(named.uri, engine.attachment(&shown, &fitted.text));
        Ok(())
    }

    fn take(&mut self, uri: &str, block: String) {
        self.supplied.push(block);
        self.attached.push(uri.to_owned());
    }

    fn image(&mut self, bytes: &[u8], name: Option<&str>) -> Result<(), String> {
        let image = Image::read(bytes, name).map_err(|error| error.to_string())?;
        self.add(image)
    }

    fn add(&mut self, image: Image) -> Result<(), String> {
        let images = &mut self.prompt.images;
        // Named in the text and attached as well, it is still one image.
        if images.iter().any(|known| known.id == image.id) {
            return Ok(());
        }
        if let Some(why) = too_many_images(images, &image) {
            return Err(why);
        }
        images.push(image);
        Ok(())
    }
}

fn cut_out(text: String, lines: Option<(usize, usize)>) -> String {
    match lines {
        Some((first, last)) => lines_of(&text, first, last),
        None => text,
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

/// An address for a message to the user: the name at its end where it has one.
pub(crate) fn shown(uri: &str) -> String {
    let url = Url::parse(uri).ok().filter(|url| url.scheme() != "data");
    let of_file =
        file_path(uri).and_then(|(path, _)| Some(path.file_name()?.to_string_lossy().into_owned()));
    let last = || {
        let path = url.as_ref()?.path().trim_end_matches('/');
        let name = path.rsplit('/').next().filter(|name| !name.is_empty())?;
        Some(percent_decoded(name))
    };
    let name = of_file.or_else(last).unwrap_or_else(|| uri.to_owned());
    let plain = name.chars().filter(|c| !c.is_control());
    plain.take(MAX_NAME_CHARS).collect()
}

/// `%C3%A4` as `ä`; what is no such code stays as it is.
fn percent_decoded(name: &str) -> String {
    let mut bytes = Vec::with_capacity(name.len());
    let mut rest = name.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        let code = after
            .get(..2)
            .and_then(|code| std::str::from_utf8(code).ok());
        let code = code.filter(|_| byte == b'%');
        let decoded = code.and_then(|code| u8::from_str_radix(code, 16).ok());
        bytes.push(decoded.unwrap_or(byte));
        rest = if decoded.is_some() {
            &after[2..]
        } else {
            after
        };
    }
    String::from_utf8_lossy(&bytes).into_owned()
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

    #[test]
    fn an_address_is_shown_by_the_name_at_its_end() {
        // (address, name)
        let cases = [
            ("untitled:Untitled-1", "Untitled-1"),
            ("attachment:///build%20log%20%C3%A4.txt", "build log ä.txt"),
            ("attachment:///100%.txt", "100%.txt"),
            ("attachment:///a/.env", ".env"),
            ("attachment:///a%0Ab", "ab"),
            ("https://example.com/a/b.csv?x=1", "b.csv"),
            ("just words", "just words"),
        ];
        for (uri, name) in cases {
            assert_eq!(shown(uri), name, "{uri}");
        }
        assert_eq!(shown(&format!("data:,{}", "x".repeat(999))).len(), 80);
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
