//! From how a repository works today to a way of working its users can rely on, in small steps.
//!
//! Two questions are kept apart: who may change the main branch, and what others get from it.
//! Protecting the branch does nothing for a repository that follows it: that one receives every
//! merge at once, protected or not. So those who follow it are moved to a version first, and the
//! main branch is protected last.
//!
//! Everything here follows from the facts and the answers of the user. No model is asked and
//! nothing is set up.

use crate::strategy::{presets, Kind, Origin, Strategy, VersionSource, Versions};
use crate::words::count;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// More steps of one kind are counted, not listed.
const MAX_MOVES: usize = 20;
const PLAIN_VERSIONS: &str = "{version}";
const FIRST_VERSION: &str = "1.0.0";

/// What is known when a plan is made.
#[derive(Debug, Clone)]
pub struct Situation {
    pub git: GitFacts,
    /// Whether others take something from this repository, if the files say so for certain.
    pub shared: Option<bool>,
    /// What it looks like, where they do not.
    pub looks_shared: bool,
    pub consumers: Vec<Consumer>,
    pub server: Server,
}

/// What Git itself says.
#[derive(Debug, Clone)]
pub struct GitFacts {
    pub main: String,
    pub strategy: Strategy,
    pub origin: Origin,
    /// The usual long-lived branches that exist.
    pub branches: Vec<String>,
    pub newest: Option<String>,
    /// Commits on the main branch that are in no version yet.
    pub unreleased: usize,
}

/// A repository that takes something from this one.
#[derive(Debug, Clone)]
pub struct Consumer {
    pub project: String,
    pub folder: String,
    /// Such as `component ci-modules/build`.
    pub what: String,
    pub takes: Takes,
    /// The use, as `repo.changeVersion` knows it.
    pub usage: String,
}

/// What a consumer gets from this repository, and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Takes {
    /// Every merge into this branch, at once.
    Branch(String),
    /// Every new version, or every one of a kind, such as `~latest` or `1.2`.
    Releases,
    /// The same until somebody changes it.
    Fixed,
    /// A variable or something that is not here decides.
    Unknown,
}

/// What the server says about the project.
#[derive(Debug, Clone)]
pub enum Server {
    /// Nobody asked it, with the reason.
    Unseen(String),
    Seen(Protection),
}

#[derive(Debug, Clone)]
pub struct Protection {
    /// The page of the project.
    pub url: String,
    /// Whether the user may change its settings. `None` if that is not known.
    pub may_set: Option<bool>,
    pub branches: Vec<BranchRule>,
    /// Whether version tags are protected; `None` if there are none to tell by.
    pub tags: Option<bool>,
    pub unknown: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BranchRule {
    pub name: String,
    pub protected: bool,
    /// Who may push without a merge request, in words.
    pub push: Option<String>,
    pub merge: Option<String>,
    pub force_push: bool,
}

/// What the user said, by question. What is missing was not answered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Answers {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub try_out: Option<TryOut>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_versions: Option<YesNo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Shared,
    Application,
}

/// How many systems a change of an application is tried on before it counts as done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TryOut {
    None,
    One,
    Two,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Review {
    /// Somebody else merges.
    Others,
    /// By merge request, and one may merge one's own.
    Own,
    /// Straight into the branch.
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum YesNo {
    Yes,
    No,
}

/// How sure a statement is, with the words of the other answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Certainty {
    Stated,
    Read,
    Guessed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuidePlan {
    pub now: Vec<Fact>,
    pub questions: Vec<Question>,
    pub options: Vec<Way>,
    /// The option the steps are for: the one that was chosen, or else the suggested one.
    pub choice: String,
    pub steps: Vec<GuideStep>,
    pub unseen: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Fact {
    pub id: &'static str,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    pub certainty: Certainty,
}

#[derive(Debug, Clone, Serialize)]
pub struct Question {
    pub id: &'static str,
    pub text: &'static str,
    pub why: &'static str,
    pub options: Vec<Choice>,
    /// What the user said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<Value>,
    /// What the plan assumes without an answer.
    pub suggested: Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct Choice {
    pub value: Value,
    pub label: &'static str,
    pub means: &'static str,
}

/// One way to work.
#[derive(Debug, Clone, Serialize)]
pub struct Way {
    pub id: &'static str,
    pub name: String,
    /// `None` if nothing changes.
    pub strategy: Option<Strategy>,
    pub why: String,
    pub costs: Vec<Cost>,
    pub suggested: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Cost {
    pub who: String,
    pub what: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepState {
    Done,
    Todo,
    /// It takes rights the user does not have.
    Others,
}

#[derive(Debug, Clone, Serialize)]
pub struct GuideStep {
    pub id: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub state: StepState,
    pub certainty: Certainty,
    /// Who can do it, if not the user or if that is not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub who: Option<String>,
    /// Who notices it.
    pub affects: String,
    /// The way back.
    pub undo: String,
    /// What to ask `actions/preview`, with a `label`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<Value>,
    /// The folder to ask it in, if it is another repository.
    #[serde(rename = "in", skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// The page where it is set by hand.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Steps that come first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    /// Nothing here shows whether it is done, so the user may say so.
    pub ask: bool,
}

impl GuideStep {
    fn new(id: impl Into<String>, text: impl Into<String>, is_done: bool) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            detail: None,
            state: if is_done {
                StepState::Done
            } else {
                StepState::Todo
            },
            certainty: Certainty::Read,
            who: None,
            affects: String::new(),
            undo: String::new(),
            action: None,
            folder: None,
            url: None,
            after: Vec::new(),
            ask: false,
        }
    }

    fn effect(mut self, affects: impl Into<String>, undo: impl Into<String>) -> Self {
        self.affects = affects.into();
        self.undo = undo.into();
        self
    }
}

/// Makes the plan. `choice` is the id of an option; `done` are the steps the user says are done.
pub fn plan(
    situation: &Situation,
    answers: &Answers,
    choice: Option<&str>,
    done: &[String],
) -> GuidePlan {
    let guide = Guide::new(situation, answers);
    let options = guide.options();
    let wanted = options.iter().find(|one| Some(one.id) == choice);
    let chosen = wanted.or_else(|| options.iter().find(|one| one.suggested));
    let (choice, strategy) = chosen.map_or(("asIs", None), |one| (one.id, one.strategy.as_ref()));
    let mut steps = strategy.map_or_else(Vec::new, |strategy| guide.steps(strategy));
    for step in steps.iter_mut().filter(|step| step.ask) {
        if done.contains(&step.id) {
            step.state = StepState::Done;
            step.certainty = Certainty::Stated;
        }
    }
    GuidePlan {
        now: guide.now(),
        questions: guide.questions(),
        choice: choice.to_owned(),
        options,
        steps,
        unseen: guide.unseen(),
    }
}

struct Guide<'a> {
    on: &'a Situation,
    answers: &'a Answers,
    role: Role,
    try_out: TryOut,
    review: Review,
    old_versions: bool,
}

impl<'a> Guide<'a> {
    fn new(on: &'a Situation, answers: &'a Answers) -> Self {
        let stages = on.git.strategy.stages.len();
        let guide = Self {
            on,
            answers,
            role: Role::Application,
            try_out: TryOut::None,
            review: answers.review.unwrap_or(Review::Own),
            old_versions: answers.old_versions == Some(YesNo::Yes),
        };
        Self {
            role: answers.role.unwrap_or_else(|| guide.likely_role()),
            try_out: answers.try_out.unwrap_or(match stages {
                0 | 1 => TryOut::None,
                2 => TryOut::One,
                _ => TryOut::Two,
            }),
            ..guide
        }
    }

    fn likely_role(&self) -> Role {
        if self.on.shared.unwrap_or(self.on.looks_shared) {
            Role::Shared
        } else {
            Role::Application
        }
    }

    fn main(&self) -> &str {
        &self.on.git.main
    }

    fn following(&self) -> impl Iterator<Item = &'a Consumer> {
        let all = self.on.consumers.iter();
        all.filter(|one| matches!(one.takes, Takes::Branch(_)))
    }

    /// The projects among the consumers `is` picks, each once.
    fn projects(&self, is: impl Fn(&Takes) -> bool) -> Vec<&'a str> {
        let all = self.on.consumers.iter().filter(|one| is(&one.takes));
        let mut names: Vec<&str> = all.map(|one| one.project.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    fn now(&self) -> Vec<Fact> {
        let git = &self.on.git;
        let main = self.main();
        let mut now = vec![Fact {
            id: "strategy",
            text: git.strategy.summary.clone(),
            evidence: Vec::new(),
            certainty: match git.origin {
                Origin::Private => Certainty::Stated,
                Origin::Shared => Certainty::Read,
                Origin::Guessed => Certainty::Guessed,
            },
        }];
        now.extend(self.consumers_now());
        now.push(Fact {
            id: "versions",
            text: match (&git.newest, git.unreleased) {
                (None, _) => "There is no version yet that others could stay on.".to_owned(),
                (Some(newest), 0) => format!("The newest version `{newest}` is what is on {main}."),
                (Some(newest), more) => format!(
                    "The newest version is `{newest}`. {} on {main} came after it.",
                    count(more, "commit")
                ),
            },
            evidence: Vec::new(),
            certainty: Certainty::Read,
        });
        if let Server::Seen(seen) = &self.on.server {
            now.push(Fact {
                id: "protection",
                text: protection_of(seen, main),
                evidence: seen.unknown.clone().into_iter().collect(),
                certainty: Certainty::Read,
            });
        }
        now
    }

    fn consumers_now(&self) -> Vec<Fact> {
        let main = self.main();
        let kinds: [(&'static str, Vec<&str>, String); 4] = [
            (
                "following",
                self.projects(|takes| matches!(takes, Takes::Branch(_))),
                "without a version, so every merge gets there at once, whoever may merge".into(),
            ),
            (
                "moving",
                self.projects(|takes| *takes == Takes::Releases),
                "in its newest version, so a new version gets there by itself, a merge does not"
                    .into(),
            ),
            (
                "fixed",
                self.projects(|takes| *takes == Takes::Fixed),
                format!(
                    "in a fixed version, so nothing on {main} gets there until somebody changes it"
                ),
            ),
            (
                "unclear",
                self.projects(|takes| *takes == Takes::Unknown),
                "in a version that cannot be read here, such as a variable".into(),
            ),
        ];
        let facts = kinds.into_iter().filter(|(_, who, _)| !who.is_empty());
        let facts = facts.map(|(id, who, how)| Fact {
            id,
            text: match who.len() {
                1 => format!("1 repository on this machine takes it {how}."),
                more => format!("{more} repositories on this machine take it {how}."),
            },
            evidence: who.into_iter().map(str::to_owned).collect(),
            certainty: Certainty::Read,
        });
        let mut facts: Vec<Fact> = facts.collect();
        if facts.is_empty() && self.role == Role::Shared {
            facts.push(Fact {
                id: "nobody",
                text: "No repository on this machine takes anything from here.".to_owned(),
                evidence: Vec::new(),
                certainty: Certainty::Read,
            });
        }
        facts
    }

    fn questions(&self) -> Vec<Question> {
        let answers = self.answers;
        let mut all = Vec::new();
        if self.on.shared.is_none() || answers.role.is_some() {
            all.push(Question {
                id: "role",
                text: "Do other repositories take something from this one?",
                why: "Then a change here can break their work, and versions protect them better \
                      than any rule for the main branch.",
                options: vec![
                    choice(
                        Role::Shared,
                        "Yes",
                        "It is a component, a library or an SDK.",
                    ),
                    choice(
                        Role::Application,
                        "No",
                        "It is an application, or used by nobody else.",
                    ),
                ],
                answer: answers.role.map(|one| json!(one)),
                suggested: json!(self.likely_role()),
            });
        }
        if self.role == Role::Shared {
            all.push(Question {
                id: "oldVersions",
                text: "Does somebody need fixes for an older version while a newer one exists?",
                why: "Only then are branches for versions worth their upkeep.",
                options: vec![
                    choice(YesNo::No, "No", "A fix comes with the next version."),
                    choice(
                        YesNo::Yes,
                        "Yes",
                        "Some cannot take the newest version yet.",
                    ),
                ],
                answer: answers.old_versions.map(|one| json!(one)),
                suggested: json!(YesNo::No),
            });
        } else {
            all.push(Question {
                id: "tryOut",
                text: "Is a change tried on a system of its own before it counts as done?",
                why: "Each such system can have a branch that says what runs there.",
                options: vec![
                    choice(
                        TryOut::None,
                        "No",
                        "The pipeline of the merge request is enough.",
                    ),
                    choice(
                        TryOut::One,
                        "On one",
                        "A branch dev comes before the main one.",
                    ),
                    choice(
                        TryOut::Two,
                        "On two",
                        "Two branches, dev and test, come before it.",
                    ),
                ],
                answer: answers.try_out.map(|one| json!(one)),
                suggested: json!(Guide::new(self.on, &Answers::default()).try_out),
            });
        }
        all.push(Question {
            id: "review",
            text: "How does a change get into the main branch?",
            why: "It decides what the protection of the branch has to say.",
            options: vec![
                choice(
                    Review::Own,
                    "By merge request",
                    "Whoever made it may merge it.",
                ),
                choice(
                    Review::Others,
                    "Somebody else merges",
                    "Maintainers merge for the others.",
                ),
                choice(
                    Review::None,
                    "Directly as well",
                    "Maintainers may push without one.",
                ),
            ],
            answer: answers.review.map(|one| json!(one)),
            suggested: json!(Review::Own),
        });
        all
    }

    /// The preset `kind`, with the names and habits of this repository.
    fn preset(&self, kind: Kind, stages: usize) -> Option<Strategy> {
        let now = &self.on.git.strategy;
        if now.kind == kind && now.stages.len() == stages && self.on.git.origin != Origin::Guessed {
            return Some(self.with_versions(now.clone()));
        }
        let all = presets(self.main(), now.versions.pattern.as_deref());
        let mut found = all
            .into_iter()
            .find(|one| one.kind == kind && one.stages.len() == stages)?;
        if now.stages.len() == stages && now.kind == kind {
            // Such as `develop`, where the preset says `dev`.
            found.stages.clone_from(&now.stages);
            found.start_from.clone_from(&now.start_from);
            found.summary.clone_from(&now.summary);
        }
        if !now.names.is_empty() {
            found.names.clone_from(&now.names);
        }
        Some(self.with_versions(found))
    }

    /// What others take has versions, whatever the past says.
    fn with_versions(&self, mut strategy: Strategy) -> Strategy {
        if self.role == Role::Shared && strategy.versions.from == VersionSource::None {
            strategy.versions = Versions {
                from: VersionSource::Tags,
                branch: Some(self.main().to_owned()),
                pattern: Some(PLAIN_VERSIONS.to_owned()),
            };
        }
        strategy
    }

    fn options(&self) -> Vec<Way> {
        let mut options = vec![self.as_is()];
        match self.role {
            Role::Shared => {
                options.extend(
                    self.preset(Kind::Trunk, 1)
                        .map(|strategy| self.by_versions(strategy)),
                );
                let releases = self.preset(Kind::ReleaseBranches, 1);
                options.extend(releases.map(|strategy| self.by_release_branches(strategy)));
            }
            Role::Application => {
                let trunk = self.preset(Kind::Trunk, 1);
                options.extend(trunk.map(|strategy| self.by_trunk(strategy)));
                let branches = if self.try_out == TryOut::One { 2 } else { 3 };
                let by_stage = self.preset(Kind::Stages, branches);
                options.extend(by_stage.map(|strategy| self.by_stages(strategy)));
            }
        }
        options
    }

    fn as_is(&self) -> Way {
        let following = self.projects(|takes| matches!(takes, Takes::Branch(_)));
        let mut costs = Vec::new();
        if !following.is_empty() {
            costs.push(cost(
                following.join(", "),
                format!("Every merge into {} reaches them at once.", self.main()),
            ));
        }
        costs.push(cost(
            "You",
            "Nothing to do. The plan can be made later as well.",
        ));
        Way {
            id: "asIs",
            name: "Change nothing".to_owned(),
            strategy: None,
            why: "Nothing here is urgent. It is a good choice while nobody has had trouble."
                .to_owned(),
            costs,
            suggested: false,
        }
    }

    fn by_versions(&self, strategy: Strategy) -> Way {
        let following = self.projects(|takes| matches!(takes, Takes::Branch(_)));
        let mut costs = vec![cost(
            "You",
            "Publish a version when others should have a change. A preview such as `1.5.0-rc.1` \
             lets one repository try it first, so no long-lived branch for development is needed.",
        )];
        if !following.is_empty() {
            costs.push(cost(
                following.join(", "),
                "One merge request each, which names a version. After that they update when they \
                 want to.",
            ));
        }
        Way {
            id: "versions",
            name: "Versions for others".to_owned(),
            strategy: Some(strategy),
            why: format!(
                "Others stay on a version until they choose the next one, so {} can move freely.",
                self.main()
            ),
            costs,
            suggested: !self.old_versions,
        }
    }

    fn by_release_branches(&self, strategy: Strategy) -> Way {
        Way {
            id: "releaseBranches",
            name: "Versions, and branches for old ones".to_owned(),
            strategy: Some(strategy),
            why: "Like versions for others, and an old version can still get a fix.".to_owned(),
            costs: vec![cost(
                "You",
                "Each fix has to go into every version that is still looked after. Worth it only \
                 if somebody cannot update.",
            )],
            suggested: self.old_versions,
        }
    }

    fn by_trunk(&self, strategy: Strategy) -> Way {
        Way {
            id: "trunk",
            name: "Main branch only".to_owned(),
            why: strategy.summary.clone(),
            strategy: Some(strategy),
            costs: vec![cost(
                "Everybody here",
                "Short branches, and a pipeline that finds mistakes before a merge.",
            )],
            suggested: self.try_out == TryOut::None,
        }
    }

    fn by_stages(&self, strategy: Strategy) -> Way {
        let more = strategy.stages.len().saturating_sub(1);
        Way {
            id: "stages",
            name: strategy.stages.join(", then "),
            why: "What runs on each system is what is on its branch, and nothing is done before \
                  it was tried there."
                .to_owned(),
            strategy: Some(strategy),
            costs: vec![cost(
                "Everybody here",
                format!(
                    "{} more for each change until it is on {}.",
                    count(more, "merge request"),
                    self.main()
                ),
            )],
            suggested: self.try_out != TryOut::None,
        }
    }

    fn steps(&self, strategy: &Strategy) -> Vec<GuideStep> {
        let mut steps = Vec::new();
        if self.role == Role::Shared {
            steps.extend(self.look());
            let version = self.version(strategy);
            let moves = self.moves(version.state);
            steps.extend([version, self.save(strategy)]);
            steps.extend(moves);
            steps.push(self.protect_tags(strategy));
        } else {
            steps.extend(self.missing_branches(strategy));
            steps.push(self.save(strategy));
            let before = strategy.stages.iter().filter(|stage| *stage != self.main());
            steps.extend(before.map(|stage| self.protect(stage, "protect:")));
        }
        let moves = steps.iter().filter(|step| {
            step.state != StepState::Done && (step.id.starts_with("move:") || step.id == "ask")
        });
        let after = moves.map(|step| step.id.clone()).collect();
        let main = self.protect(self.main(), "");
        steps.push(GuideStep {
            id: "protectMain".to_owned(),
            after,
            ..main
        });
        steps
    }

    /// Who takes something from here: seen on this machine, and to be asked for elsewhere.
    fn look(&self) -> [GuideStep; 2] {
        let following = self.projects(|takes| matches!(takes, Takes::Branch(_)));
        let all = self.projects(|_| true);
        let text = format!(
            "See who follows a branch of this repository: {} of {} on this machine",
            following.len(),
            all.len()
        );
        let mut look = GuideStep::new("look", text, true).effect("Nobody", "Nothing was changed.");
        look.detail = (!following.is_empty()).then(|| following.join("\n"));
        let mut ask = GuideStep::new("ask", "Ask who else uses this repository", false)
            .effect("Nobody", "Nothing is changed.");
        ask.detail = Some(
            "Only repositories on this machine were looked at. The search of your GitLab server \
             for the path of this project finds more, and so does a question to your colleagues."
                .to_owned(),
        );
        ask.certainty = Certainty::Guessed;
        ask.ask = true;
        [look, ask]
    }

    fn version(&self, strategy: &Strategy) -> GuideStep {
        let (git, main) = (&self.on.git, self.main());
        let affects = "Nobody at first. Whoever takes the newest version gets it.";
        let undo = "A version stays. If it is wrong, publish the next one.";
        let mut action = json!({ "kind": "git.newTag", "on": main, "label": "Publish version" });
        let text = match (&git.newest, git.unreleased) {
            (Some(newest), 0) => {
                let text = format!("Have a version of what is on {main}: `{newest}`");
                return GuideStep::new("version", text, true).effect(affects, undo);
            }
            (Some(_), _) => format!("Publish a version of what is on {main} now"),
            (None, _) => {
                let pattern = strategy.versions.pattern.as_deref();
                let pattern = pattern.unwrap_or(PLAIN_VERSIONS);
                action["name"] = pattern.replacen(PLAIN_VERSIONS, FIRST_VERSION, 1).into();
                format!("Publish a first version of what is on {main} now")
            }
        };
        let mut step = GuideStep::new("version", text, false).effect(affects, undo);
        step.detail = Some(
            "Whoever follows the branch today then finds exactly the same under a version, and \
             moving there changes nothing for them."
                .to_owned(),
        );
        step.action = Some(action);
        step
    }

    fn save(&self, strategy: &Strategy) -> GuideStep {
        let git = &self.on.git;
        let is_saved = git.origin != Origin::Guessed && git.strategy == *strategy;
        let mut step = GuideStep::new("save", "Write down how changes travel here", is_saved)
            .effect(
                "You alone. Shared with the team it becomes a file of the repository.",
                "Forget the choice, or choose another one.",
            );
        if !is_saved {
            step.detail = Some(strategy.summary.clone());
            step.action = Some(json!({
                "kind": "git.saveStrategy", "strategy": strategy, "origin": "private",
                "label": "Save",
            }));
        }
        step
    }

    /// One step for each repository that follows a branch.
    fn moves(&self, version: StepState) -> Vec<GuideStep> {
        let all: Vec<&Consumer> = self.following().collect();
        let mut steps: Vec<GuideStep> = Vec::new();
        for one in all.iter().take(MAX_MOVES) {
            let Takes::Branch(branch) = &one.takes else {
                continue;
            };
            let id = format!("move:{}:{}", one.project, one.usage);
            let text = format!(
                "Move {} from `{branch}` to a version: {}",
                one.project, one.what
            );
            let mut step = GuideStep::new(id, text, false).effect(
                format!("{}: later merges here no longer reach it.", one.project),
                format!("Write `{branch}` there again."),
            );
            step.detail = Some(format!(
                "Change it on a branch of {} and open one merge request, so that its own pipeline \
                 shows whether everything still works.",
                one.project
            ));
            step.folder = Some(one.folder.clone());
            match &self.on.git.newest {
                Some(newest) if version == StepState::Done => {
                    step.action = Some(json!({
                        "kind": "repo.changeVersion", "use": one.usage, "to": newest,
                        "label": format!("Change to {newest}"),
                    }));
                }
                _ => step.after.push("version".to_owned()),
            }
            steps.push(step);
        }
        if let Some(more) = all.len().checked_sub(MAX_MOVES).filter(|&more| more > 0) {
            let text = format!("Move {more} more, which are listed when these are done");
            let step = GuideStep::new("move:more", text, false);
            steps.push(step.effect("One repository at a time.", "As for the others."));
        }
        steps
    }

    /// The first step where a rule is set on the server, with who can set it.
    fn on_server(&self, mut step: GuideStep, section: &str) -> GuideStep {
        match &self.on.server {
            Server::Unseen(_) => {
                step.certainty = Certainty::Guessed;
                step.who = Some("Somebody with the role Maintainer on the server".to_owned());
                step.ask = step.state != StepState::Done;
            }
            Server::Seen(seen) => {
                let page = seen.url.trim_end_matches('/');
                step.url = Some(format!("{page}/-/settings/repository#{section}"));
                if step.state != StepState::Done && seen.may_set != Some(true) {
                    step.who = Some("Somebody with the role Maintainer in the project".to_owned());
                    if seen.may_set == Some(false) {
                        step.state = StepState::Others;
                    }
                }
            }
        }
        step
    }

    fn protect_tags(&self, strategy: &Strategy) -> GuideStep {
        let is_protected = match &self.on.server {
            Server::Seen(seen) => seen.tags,
            Server::Unseen(_) => None,
        };
        let pattern = strategy.versions.pattern.as_deref();
        let tags = match pattern.unwrap_or(PLAIN_VERSIONS) {
            PLAIN_VERSIONS => "*.*.*".to_owned(),
            pattern => pattern.replacen(PLAIN_VERSIONS, "*", 1),
        };
        let is_done = is_protected == Some(true);
        let mut step = GuideStep::new("protectTags", "Protect the version tags", is_done).effect(
            "Whoever publishes versions: only the roles you allow can do it from then on.",
            "Remove the rule on the same page.",
        );
        step.detail = (!is_done).then(|| {
            format!(
                "A version somebody relies on must not change behind their back. Settings, \
                 Repository, Protected tags: add `{tags}` and allow Maintainers to create it. If a \
                 job publishes versions, allow its token first."
            )
        });
        let mut step = self.on_server(step, "js-protected-tags-settings");
        // Without a tag to tell by, only the user knows.
        step.ask |= !is_done && is_protected.is_none();
        step
    }

    fn missing_branches(&self, strategy: &Strategy) -> Vec<GuideStep> {
        let main = self.main();
        let stages = strategy.stages.iter().filter(|stage| *stage != main);
        let steps = stages.map(|stage| {
            let is_there = self.on.git.branches.contains(stage);
            let text = if is_there {
                format!("Have a branch `{stage}`")
            } else {
                format!("Create the branch `{stage}` from {main}")
            };
            let mut step = GuideStep::new(format!("branch:{stage}"), text, is_there).effect(
                "Nobody until somebody uses it.",
                format!("Delete `{stage}` while nothing else is on it."),
            );
            if !is_there {
                step.detail = Some(
                    "Create it, push it, and point the pipeline of the system at it.".to_owned(),
                );
                step.action = Some(json!({
                    "kind": "git.newBranch", "template": "{text}", "text": stage, "from": main,
                    "label": format!("Create {stage}"),
                }));
            }
            step
        });
        steps.collect()
    }

    fn protect(&self, branch: &str, prefix: &str) -> GuideStep {
        let rule = match &self.on.server {
            Server::Seen(seen) => seen.branches.iter().find(|rule| rule.name == branch),
            Server::Unseen(_) => None,
        };
        let is_done = rule.is_some_and(|rule| self.is_enough(rule));
        let text = if rule.is_some_and(|rule| rule.protected && !is_done) {
            format!("Tighten the protection of `{branch}`")
        } else {
            format!("Protect the branch `{branch}`")
        };
        let mut step = GuideStep::new(format!("{prefix}{branch}"), text, is_done).effect(
            "Everybody who pushes there today. Repositories that take something from here notice \
             nothing.",
            "Change the rule on the same page. No commit is touched.",
        );
        let (merge, push) = match self.review {
            Review::Own => ("Developers and Maintainers", "no one"),
            Review::Others => ("Maintainers", "no one"),
            Review::None => ("Developers and Maintainers", "Maintainers"),
        };
        step.detail = (!is_done).then(|| {
            format!(
                "Settings, Repository, Protected branches, `{branch}`: allowed to merge: {merge}; \
                 allowed to push and merge: {push}; force push off. If a job pushes to it, allow \
                 its token first."
            )
        });
        let is_unclear = rule.is_some_and(|rule| rule.protected && rule.merge.is_none());
        let mut step = self.on_server(step, "js-protected-branches-settings");
        if is_unclear && !is_done {
            // GitLab says that there is a rule and not which one.
            step.certainty = Certainty::Guessed;
            step.ask = true;
        }
        step
    }

    fn is_enough(&self, rule: &BranchRule) -> bool {
        let nobody = |who: &Option<String>| who.as_deref() == Some("No one");
        rule.protected
            && !rule.force_push
            && match self.review {
                Review::None => true,
                Review::Own => nobody(&rule.push),
                Review::Others => {
                    let merge = rule.merge.as_deref().unwrap_or("Developers");
                    nobody(&rule.push) && !merge.contains("Developers")
                }
            }
    }

    fn unseen(&self) -> Vec<String> {
        let mut unseen = Vec::new();
        if self.role == Role::Shared {
            unseen.push(
                "Only repositories on this machine were looked at, as they are here. Others on \
                 the server may take something from this one too."
                    .to_owned(),
            );
        }
        match &self.on.server {
            Server::Unseen(why) => unseen.push(format!(
                "Who may change the branches and tags on the server is not known. {why}"
            )),
            Server::Seen(seen) => unseen.extend(seen.unknown.clone()),
        }
        unseen
    }
}

fn protection_of(seen: &Protection, main: &str) -> String {
    let Some(rule) = seen.branches.iter().find(|rule| rule.name == main) else {
        return format!("There is no branch {main} on the server.");
    };
    if !rule.protected {
        return format!("{main} is not protected: everybody who may push can change it directly.");
    }
    let who = |who: &Option<String>| who.clone().unwrap_or_else(|| "not known".to_owned());
    let force = if rule.force_push {
        " Its history can be replaced."
    } else {
        ""
    };
    format!(
        "{main} is protected. May push without a merge request: {}. May merge: {}.{force}",
        who(&rule.push),
        who(&rule.merge)
    )
}

fn choice(value: impl Serialize, label: &'static str, means: &'static str) -> Choice {
    Choice {
        value: json!(value),
        label,
        means,
    }
}

fn cost(who: impl Into<String>, what: impl Into<String>) -> Cost {
    Cost {
        who: who.into(),
        what: what.into(),
    }
}

#[cfg(test)]
mod tests;
