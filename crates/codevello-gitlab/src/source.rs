//! The files that were read, with the places in them that an editor asks about.

use crate::yaml::{parse, FileId, Parsed, Span};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// GitLab itself refuses configuration files above one megabyte by default.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// Where a text comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Place {
    /// A file as it is on disk or open in the editor.
    Disk(PathBuf),
    /// A file as it was committed: repository, full commit id, path inside the repository.
    Commit {
        repo: PathBuf,
        id: String,
        path: String,
    },
    /// The same as the GitLab server sent it: project, full commit id, path.
    Server {
        project: String,
        id: String,
        path: String,
    },
}

#[derive(Debug)]
pub struct Source {
    pub place: Place,
    pub text: String,
    pub parsed: Parsed,
    lines: Vec<usize>,
}

/// Line and column as the Language Server Protocol counts them: from zero, in UTF-16 units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub line: usize,
    pub character: usize,
}

impl Source {
    fn new(place: Place, text: String, id: FileId) -> Self {
        let parsed = parse(&text, id);
        let breaks = text.match_indices('\n').map(|(at, _)| at + 1);
        let lines = std::iter::once(0).chain(breaks).collect();
        Self {
            place,
            text,
            parsed,
            lines,
        }
    }

    pub fn position(&self, offset: usize) -> Position {
        let offset = offset.min(self.text.len());
        let line = self.lines.partition_point(|&start| start <= offset) - 1;
        let before = self.text.get(self.lines[line]..offset).unwrap_or("");
        Position {
            line,
            character: before.encode_utf16().count(),
        }
    }

    pub fn offset(&self, position: Position) -> usize {
        let Some(&start) = self.lines.get(position.line) else {
            return self.text.len();
        };
        let line = self.text[start..].split('\n').next().unwrap_or("");
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut units = 0;
        for (at, c) in line.char_indices() {
            if units >= position.character {
                return start + at;
            }
            units += c.len_utf16();
        }
        start + line.len()
    }

    /// The line `offset` is on, without its line break, and where it starts.
    pub fn line_at(&self, offset: usize) -> (usize, &str) {
        let line = self.position(offset).line;
        (self.lines[line], self.line(line))
    }

    pub fn line(&self, line: usize) -> &str {
        let Some(&start) = self.lines.get(line) else {
            return "";
        };
        let text = self.text[start..].split('\n').next().unwrap_or("");
        text.strip_suffix('\r').unwrap_or(text)
    }

    pub fn slice(&self, span: Span) -> &str {
        self.text.get(span.start..span.end).unwrap_or("")
    }

    /// The comment lines directly above the line of `offset`: what a job says about itself.
    pub fn comment_above(&self, offset: usize) -> Option<String> {
        const MAX_LINES: usize = 12;
        let line = self.position(offset).line;
        let mut comment: Vec<&str> = (0..line)
            .rev()
            .take(MAX_LINES)
            .map_while(|line| self.line(line).trim().strip_prefix('#'))
            .map(|text| text.trim_matches(['#', ' ', '=', '-', '*']))
            .collect();
        comment.reverse();
        let comment = comment.join("\n").trim().to_owned();
        (!comment.is_empty()).then_some(comment)
    }
}

/// Clocks of file systems move in steps of some milliseconds.
const CLOCK_STEP: Duration = Duration::from_millis(50);

/// Whether a time of change tells a later change apart. Two changes within one step of the clock
/// have the same time, so what has only just changed has to be looked at again.
pub fn is_settled(modified: Option<SystemTime>) -> bool {
    modified.is_none_or(|modified| match modified.elapsed() {
        Ok(age) => age >= CLOCK_STEP,
        // The clock of a server that is ahead: waiting for it would mean to read for ever.
        Err(ahead) => ahead.duration() >= CLOCK_STEP,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    length: u64,
}

struct Kept {
    source: Arc<Source>,
    /// `None` for text that cannot change, what the editor holds or a commit, and for a file that
    /// changed so recently that it is read again.
    stamp: Option<Stamp>,
}

/// Every file read so far. A file keeps its id when its text changes, and the text of a commit
/// is read once.
#[derive(Default)]
pub struct FileStore {
    files: Vec<Kept>,
    ids: HashMap<Place, FileId>,
    open: HashMap<PathBuf, FileId>,
}

impl FileStore {
    pub fn get(&self, id: FileId) -> &Arc<Source> {
        &self.files[id.0].source
    }

    /// Like [`Self::get`], for an id that came from outside.
    pub fn try_get(&self, id: FileId) -> Option<&Arc<Source>> {
        self.files.get(id.0).map(|kept| &kept.source)
    }

    pub fn known(&self, place: &Place) -> Option<FileId> {
        self.ids.get(place).copied()
    }

    fn put(&mut self, place: Place, text: String, stamp: Option<Stamp>) -> FileId {
        let next = FileId(self.files.len());
        let id = *self.ids.entry(place.clone()).or_insert(next);
        let source = Arc::new(Source::new(place, text, id));
        let kept = Kept { source, stamp };
        if id == next {
            self.files.push(kept);
        } else {
            self.files[id.0] = kept;
        }
        id
    }

    pub fn put_commit(&mut self, place: Place, text: String) -> FileId {
        self.put(place, text, None)
    }

    /// Takes the text the editor holds; it counts instead of the file until [`Self::close`].
    pub fn open(&mut self, path: PathBuf, text: String) -> FileId {
        let id = self.put(Place::Disk(path.clone()), text, None);
        self.open.insert(path, id);
        id
    }

    pub fn close(&mut self, path: &Path) {
        if let Some(id) = self.open.remove(path) {
            // An impossible length makes the next reader look at the disk.
            self.files[id.0].stamp = Some(Stamp {
                modified: None,
                length: u64::MAX,
            });
        }
    }

    pub fn is_open(&self, path: &Path) -> bool {
        self.open.contains_key(path)
    }

    /// The file at `path`, read again if it changed. `None` if it is no readable text file or
    /// too large.
    pub fn read(&mut self, path: &Path) -> Option<FileId> {
        if let Some(id) = self.open.get(path) {
            return Some(*id);
        }
        let about = fs::metadata(path).ok()?;
        // Reading a pipe or a device could wait for ever.
        if !about.is_file() || about.len() > MAX_FILE_BYTES {
            return None;
        }
        let stamp = Some(Stamp {
            modified: about.modified().ok(),
            length: about.len(),
        });
        let place = Place::Disk(path.to_owned());
        if let Some(id) = self.known(&place) {
            if self.files[id.0].stamp == stamp {
                return Some(id);
            }
        }
        let is_settled = is_settled(about.modified().ok());
        let text = read_text(path, MAX_FILE_BYTES)?;
        Some(self.put(place, text, stamp.filter(|_| is_settled)))
    }
}

/// The text of a file of at most `limit` bytes.
pub fn read_text(path: &Path, limit: u64) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    let fits = u64::try_from(bytes.len()).is_ok_and(|length| length <= limit);
    fits.then(|| String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_count_as_editors_do() {
        let mut files = FileStore::default();
        let id = files.open("x".into(), "a: 1\r\n\u{1f600}ü: x\n".to_owned());
        let source = files.get(id);
        let colon = source.text.find("ü:").unwrap() + 2;
        let position = source.position(colon);
        assert_eq!((position.line, position.character), (1, 3));
        assert_eq!(source.offset(position), colon);
        let beyond = |line, character| source.offset(Position { line, character });
        assert_eq!(beyond(0, 99), 4, "the line break is not part of the line");
        assert_eq!(beyond(99, 0), source.text.len());
    }

    #[test]
    fn the_editor_counts_before_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.yml");
        fs::write(&path, "a: 1\n").unwrap();
        let mut files = FileStore::default();
        let id = files.read(&path).unwrap();
        assert_eq!(files.open(path.clone(), "a: 2\n".to_owned()), id);
        assert_eq!(files.read(&path), Some(id));
        assert_eq!(files.get(id).text, "a: 2\n");
        files.close(&path);
        files.read(&path).unwrap();
        assert_eq!(files.get(id).text, "a: 1\n");
        fs::write(&path, "a: 34\n").unwrap();
        files.read(&path).unwrap();
        assert_eq!(files.get(id).text, "a: 34\n");
        fs::write(&path, vec![b' '; 1024 * 1024 + 1]).unwrap();
        assert_eq!(files.read(&path), None);
        assert_eq!(files.read(dir.path()), None);
    }

    #[test]
    fn a_job_is_described_by_the_comment_above_it() {
        let mut files = FileStore::default();
        let text = "# far away\n\n# ---- Build ----\n# Makes the package.\nbuild:\n  script: x\n";
        let id = files.open("x".into(), text.to_owned());
        let at = text.find("build:").unwrap();
        let comment = files.get(id).comment_above(at);
        assert_eq!(comment.as_deref(), Some("Build\nMakes the package."));
        assert_eq!(files.get(id).comment_above(0), None);
    }
}
