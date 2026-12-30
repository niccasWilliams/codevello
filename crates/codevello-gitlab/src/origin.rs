//! What a GitLab server knows that this machine does not: a version that was never fetched, or
//! a project nobody checked out.
//!
//! This crate talks to no server. It writes down what it lacks, whoever runs it has an
//! [`Origin`] look it up, and the answer is kept here. Until then the best guess of this
//! machine counts, so that nothing waits for a network.

use crate::repos::ServerBelow;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long a refusal counts. Somebody may sign in, or be back in reach of the server.
const REFUSAL_KEPT: Duration = Duration::from_secs(60);
/// How long a version stands for the same commit. A branch moves, and `1.2` does with a release.
const VERSION_KEPT: Duration = Duration::from_secs(300);
/// More than any pipeline includes. Beyond that the answers are asked for anew.
const MAX_KEPT: usize = 4_000;

/// A project as the pipeline that asks for it sees it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Target {
    /// The repository whose pipeline it is. Only the server this one lies on may be asked.
    pub root: PathBuf,
    /// The server a component names, if it is not written the way the repository names its own.
    pub host: Option<String>,
    pub project: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Question {
    pub from: Target,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum What {
    /// The commit a tag, branch, commit or partial version stands for; `None` is the default
    /// branch.
    Version(Option<String>),
    File {
        commit: String,
        path: String,
    },
    /// The paths of all files.
    Files {
        commit: String,
    },
    /// The names of all tags.
    Versions,
    /// The variables set for the project and its groups: their names, never a value.
    Variables,
    /// The names of the environments.
    Environments,
    /// The projects the user works in; the project asked with does not matter.
    Projects,
}

/// A variable somebody set in GitLab. There is no field for its value, so that none can get here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerVariable {
    pub name: String,
    pub about: String,
    /// The group it is set for; `None` for the project itself.
    pub group: Option<String>,
    /// Only pipelines for protected branches and tags get it.
    pub protected: bool,
    /// The environments whose jobs get it, `*` for all.
    pub scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The commit, and the name it was found by: `1.4.2` for `1`.
    Version {
        commit: String,
        name: String,
    },
    File(String),
    Files(Vec<String>),
    /// Of versions, environments or projects.
    Names(Vec<String>),
    Variables(Vec<ServerVariable>),
    /// The server was asked and has no such thing.
    Nothing,
}

/// Why the server gave no answer, as a sentence that says what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub why: String,
    /// The next question would be refused as well: nobody is signed in, or there is no network.
    pub everything: bool,
}

/// Looks something up on a server, and changes nothing there or here.
pub trait Origin: Send + Sync {
    /// May take as long as a network takes: it is called on a thread of its own.
    fn look_up(&self, question: &Question) -> Result<Answer, Refusal>;

    /// The servers the user is signed in to that are below a path. Asks nobody.
    fn below_a_path(&self) -> Vec<ServerBelow> {
        Vec::new()
    }
}

/// What is known about a question right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Known {
    Answer(Answer),
    /// It was asked, or will be in a moment.
    Waiting,
    Refused(String),
    /// There is nobody to ask.
    Off,
}

/// The questions and answers of one session.
#[derive(Default)]
pub struct Answers {
    /// Whether there is anybody to ask.
    pub on: bool,
    kept: HashMap<Question, (Instant, Result<Answer, Refusal>)>,
    /// Repositories whose server refuses everything for now.
    refusing: HashMap<PathBuf, (Instant, Refusal)>,
    wanted: Vec<Question>,
    asked: HashSet<Question>,
}

impl Answers {
    /// The answer as far as it is there. What is missing or old is noted down.
    pub fn about(&mut self, question: Question) -> Known {
        if !self.on {
            return Known::Off;
        }
        if let Some((since, refusal)) = self.refusing.get(&question.from.root) {
            if since.elapsed() < REFUSAL_KEPT {
                let kept = self.kept.get(&question);
                return match kept {
                    Some((_, Ok(answer))) => Known::Answer(answer.clone()),
                    _ => Known::Refused(refusal.why.clone()),
                };
            }
        }
        let kept = self.kept.get(&question).map(|(since, answer)| {
            let limit = match (answer, &question.what) {
                (Err(_), _) | (Ok(Answer::Nothing), What::Version(_)) => Some(REFUSAL_KEPT),
                // A commit never changes.
                (Ok(_), What::File { .. } | What::Files { .. }) => None,
                (Ok(_), _) => Some(VERSION_KEPT),
            };
            let is_old = limit.is_some_and(|limit| since.elapsed() >= limit);
            let known = match answer {
                Ok(answer) => Known::Answer(answer.clone()),
                Err(refusal) => Known::Refused(refusal.why.clone()),
            };
            (known, is_old)
        });
        let (known, is_open) = kept.unwrap_or((Known::Waiting, true));
        if is_open && !self.asked.contains(&question) && !self.wanted.contains(&question) {
            self.wanted.push(question);
        }
        known
    }

    pub fn has_wanted(&self) -> bool {
        !self.wanted.is_empty()
    }

    /// Whether something was asked that is not answered yet.
    pub fn is_waiting(&self) -> bool {
        !self.asked.is_empty()
    }

    /// Drops what was noted down for a text that has changed since: half a version number is
    /// nothing to ask a server about.
    pub fn forget_wanted(&mut self) {
        self.wanted.clear();
    }

    /// The questions to ask now.
    pub fn take_wanted(&mut self) -> Vec<Question> {
        let wanted = std::mem::take(&mut self.wanted);
        self.asked.extend(wanted.iter().cloned());
        wanted
    }

    pub fn put(&mut self, question: Question, answer: Result<Answer, Refusal>) {
        self.asked.remove(&question);
        let now = Instant::now();
        match &answer {
            Err(refusal) if refusal.everything => {
                let root = question.from.root.clone();
                self.refusing.insert(root, (now, refusal.clone()));
                // What was known before is still the best there is.
                if matches!(self.kept.get(&question), Some((_, Ok(_)))) {
                    return;
                }
            }
            _ => {
                self.refusing.remove(&question.from.root);
            }
        }
        if self.kept.len() >= MAX_KEPT {
            self.kept.clear();
        }
        self.kept.insert(question, (now, answer));
    }

    /// Asks again for what was refused or not there: the user may have signed in.
    pub fn try_again(&mut self) {
        self.refusing.clear();
        self.kept
            .retain(|_, (_, answer)| !matches!(answer, Err(_) | Ok(Answer::Nothing)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(version: &str) -> Question {
        Question {
            from: Target {
                root: "/app".into(),
                host: None,
                project: "platform/ci".to_owned(),
            },
            what: What::Version(Some(version.to_owned())),
        }
    }

    #[test]
    fn a_question_is_asked_once_and_its_answer_kept() {
        let mut answers = Answers::default();
        assert_eq!(answers.about(question("1.0")), Known::Off);
        answers.on = true;
        assert_eq!(answers.about(question("1.0")), Known::Waiting);
        assert_eq!(answers.about(question("1.0")), Known::Waiting);
        assert_eq!(answers.take_wanted(), [question("1.0")]);
        answers.about(question("1.0"));
        assert!(!answers.has_wanted() && answers.is_waiting());
        let answer = Answer::Version {
            commit: "a".repeat(40),
            name: "1.0".to_owned(),
        };
        answers.put(question("1.0"), Ok(answer.clone()));
        assert_eq!(answers.about(question("1.0")), Known::Answer(answer));
        assert!(!answers.has_wanted() && !answers.is_waiting());
    }

    #[test]
    fn a_server_that_refuses_everything_is_left_alone_until_somebody_signs_in() {
        let mut answers = Answers {
            on: true,
            ..Answers::default()
        };
        let refusal = Refusal {
            why: "Sign in.".to_owned(),
            everything: true,
        };
        answers.put(question("1.0"), Err(refusal));
        let refused = Known::Refused("Sign in.".to_owned());
        assert_eq!(answers.about(question("2.0")), refused);
        assert!(!answers.has_wanted());
        answers.try_again();
        assert_eq!(answers.about(question("2.0")), Known::Waiting);
        answers.forget_wanted();
        assert_eq!(answers.take_wanted(), []);
    }
}
