//! How a repository works, concluded from its branches, tags and merges. Where they say little,
//! this says so and invents nothing.

use crate::error::GitError;
use crate::repo::{Refs, Repo};
use crate::strategy::{
    presets, usual_names, Kind, MergeRequestDefaults, NameTemplate, Strategy, VersionSource,
    Versions,
};
use crate::version::{series, tags};
use std::collections::BTreeMap;

/// Usual names of long-lived branches, in the order changes travel. The main branch stands
/// between `test` and `production`.
const DEV: [&str; 4] = ["dev", "develop", "development", "integration"];
const TEST: [&str; 10] = [
    "test",
    "testing",
    "qa",
    "uat",
    "acceptance",
    "staging",
    "stage",
    "preprod",
    "pre-prod",
    "pre-production",
];
const PRODUCTION: [&str; 4] = ["production", "prod", "live", "stable"];
/// Merges into a branch that are looked at.
const MAX_MERGES: usize = 200;
/// Fewer merges than this show no habit.
const FEW: usize = 3;
/// The newest versions, whose branch is looked for.
const RECENT_VERSIONS: usize = 10;

pub(crate) struct Detected {
    pub strategy: Strategy,
    pub evidence: Vec<String>,
}

/// Where the merges into one branch came from.
#[derive(Default)]
struct Merges {
    total: usize,
    from: BTreeMap<String, usize>,
}

pub(crate) async fn detect(repo: &Repo, refs: &Refs) -> Result<Detected, GitError> {
    let remote = repo.main_remote();
    let names: Vec<&str> = match remote {
        Some(remote) if refs.of_remote(remote).next().is_some() => refs.of_remote(remote).collect(),
        _ => refs.heads.keys().map(String::as_str).collect(),
    };
    let mut evidence = Vec::new();
    let default = repo.default_branch(refs);
    let main = match &default {
        Some(name) => name.clone(),
        // The only branch there is, or what a first commit would go to.
        None if names.len() == 1 => names[0].to_owned(),
        None => repo
            .setting("init.defaultbranch")
            .unwrap_or("main")
            .to_owned(),
    };
    if repo.dir.join("shallow").exists() || repo.common.join("shallow").exists() {
        evidence.push(
            "Only a part of the history is on this machine, so this is less certain.".to_owned(),
        );
    }

    let mut stages = long_lived(&names, &main);
    let commits: Vec<Option<String>> = (stages.iter())
        .map(|stage| tip(repo, refs, stage).map(str::to_owned))
        .collect();
    let (merges, tags) = tokio::join!(all_merges(repo, &commits), tags(repo));
    let (merges, tags) = (merges?, tags?);
    let merges: BTreeMap<String, Merges> = stages.iter().cloned().zip(merges).collect();
    in_order(&mut stages, &merges);

    let releases = names.iter().filter(|name| is_release(name)).count();
    let kind = kind_of(&stages, &merges, releases, &main, &mut evidence);
    let versions = versions(repo, refs, &stages, &tags, &mut evidence).await?;
    if kind == Kind::Custom && !names.is_empty() {
        evidence.push("No fixed way shows. Choose one if you follow one.".to_owned());
    }
    let start_from = stages.first().cloned().unwrap_or_else(|| main.clone());
    let strategy = Strategy {
        kind,
        name: match kind {
            Kind::Stages => stages.join(" → "),
            Kind::Trunk => format!("Everything into {main}"),
            Kind::ReleaseBranches => "Release branches".to_owned(),
            Kind::Custom => "No fixed way".to_owned(),
        },
        summary: match kind {
            Kind::Stages => format!("A change goes to {}.", stages.join(", then ")),
            Kind::Trunk => format!("Branches start from {main} and go back to it."),
            Kind::ReleaseBranches => {
                format!("Work goes to {main}. Each release has a branch of its own.")
            }
            Kind::Custom => "Nobody has said yet how changes travel here.".to_owned(),
        },
        names: names_in_use(&names, &stages),
        stages,
        start_from,
        merge_request: MergeRequestDefaults::default(),
        versions,
    };
    Ok(Detected { strategy, evidence })
}

pub(crate) fn offers(detected: &Strategy) -> Vec<Strategy> {
    presets(detected.last_stage(), detected.versions.pattern.as_deref())
}

/// The commit of a branch as the server had it last, otherwise as it is here.
pub(crate) fn tip<'a>(repo: &Repo, refs: &'a Refs, branch: &str) -> Option<&'a str> {
    let fetched = repo
        .main_remote()
        .and_then(|remote| refs.tracking(remote, branch));
    let found = fetched.or_else(|| refs.heads.get(branch));
    found.map(|one| one.commit.as_str())
}

/// The long-lived branches among `names`, in the usual order. `default` is one of them.
fn long_lived(names: &[&str], default: &str) -> Vec<String> {
    let first = |usual: &[&str]| {
        let mut found = usual.iter().filter(|name| names.contains(name));
        found.next().map(|&name| name.to_owned())
    };
    let is_usual = |name| DEV.contains(&name) || TEST.contains(&name) || PRODUCTION.contains(&name);
    // Some teams have new clones start with the branch for development.
    let main = if is_usual(default) {
        first(&["main", "master"])
    } else {
        Some(default.to_owned())
    };
    let (dev, test, production) = (first(&DEV), first(&TEST), first(&PRODUCTION));
    // With a branch for production and none for development, work begins on the main one.
    let order = if dev.is_none() && production.is_some() {
        [main, test, production, None]
    } else {
        [dev, test, main, production]
    };
    let stages: Vec<String> = order.into_iter().flatten().collect();
    if stages.is_empty() {
        vec![default.to_owned()]
    } else {
        stages
    }
}

async fn all_merges(repo: &Repo, tips: &[Option<String>]) -> Result<Vec<Merges>, GitError> {
    let mut all = Vec::new();
    for tip in tips {
        all.push(match tip {
            Some(tip) => merges_into(repo, tip).await?,
            None => Merges::default(),
        });
    }
    Ok(all)
}

async fn merges_into(repo: &Repo, tip: &str) -> Result<Merges, GitError> {
    let most = format!("--max-count={MAX_MERGES}");
    let text = repo
        .ask(&[
            "log",
            "--no-ext-diff",
            "--first-parent",
            "--merges",
            &most,
            "--format=%s",
            tip,
        ])
        .await?;
    let mut merges = Merges::default();
    for source in text.lines().filter_map(source_of) {
        merges.total += 1;
        *merges.from.entry(source.to_owned()).or_default() += 1;
    }
    Ok(merges)
}

/// The branch the subject of a merge commit names.
fn source_of(subject: &str) -> Option<&str> {
    if let Some(rest) = subject.strip_prefix("Merge pull request #") {
        let (_, from) = rest.split_once(" from ")?;
        return from.split_once('/').map(|(_, branch)| branch);
    }
    let rest = subject.strip_prefix("Merge ")?;
    let rest = rest.strip_prefix("remote-tracking ").unwrap_or(rest);
    let (name, after) = rest.strip_prefix("branch '")?.split_once('\'')?;
    // `Merge branch 'dev' of <server> into dev` only brings the same branch up to date.
    if after.starts_with(" of ") {
        return None;
    }
    Some(name.strip_prefix("origin/").unwrap_or(name))
}

/// Swaps neighbours whose merges clearly go the other way than their names suggest.
fn in_order(stages: &mut [String], merges: &BTreeMap<String, Merges>) {
    let count = |from: &str, into: &str| {
        let into = merges.get(into);
        into.and_then(|into| into.from.get(from))
            .copied()
            .unwrap_or_default()
    };
    for _ in 0..stages.len() {
        for at in 1..stages.len() {
            let (forth, back) = (
                count(&stages[at - 1], &stages[at]),
                count(&stages[at], &stages[at - 1]),
            );
            if back >= FEW && back > 2 * forth {
                stages.swap(at - 1, at);
            }
        }
    }
}

fn kind_of(
    stages: &[String],
    merges: &BTreeMap<String, Merges>,
    releases: usize,
    main: &str,
    evidence: &mut Vec<String>,
) -> Kind {
    if stages.len() > 1 {
        evidence.push(format!("There are branches named {}.", listed(stages)));
        let mut is_shown = false;
        for pair in stages.windows(2) {
            let Some(into) = merges.get(&pair[1]).filter(|into| into.total > 0) else {
                continue;
            };
            let from = into.from.get(&pair[0]).copied().unwrap_or_default();
            evidence.push(format!(
                "{from} of the last {} merges into {} came from {}.",
                into.total, pair[1], pair[0]
            ));
            is_shown |= from > 0;
        }
        if !is_shown {
            evidence.push(
                "No merge from one of them to the next was found; the order is a guess from \
                 their names."
                    .to_owned(),
            );
        }
        return Kind::Stages;
    }
    if releases >= 2 {
        evidence.push(format!("{releases} branches are named like releases."));
        return Kind::ReleaseBranches;
    }
    match merges.get(main).map_or(0, |into| into.total) {
        0 => evidence.push(format!(
            "There is no merge into {main} in what was looked at."
        )),
        1 => evidence.push(format!("There is one merge into {main}.")),
        total => {
            evidence.push(format!(
                "The last {total} merges into {main} came from other branches."
            ));
            if total >= FEW {
                return Kind::Trunk;
            }
        }
    }
    Kind::Custom
}

fn listed(names: &[String]) -> String {
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// `release/1.4`, `release-1.4`, `1.4-stable`, `1.x`
fn is_release(name: &str) -> bool {
    let low = name.to_lowercase();
    let has_digit = low.contains(|c: char| c.is_ascii_digit());
    let is_named = ["release", "releases", "hotfix-release"]
        .iter()
        .any(|word| {
            low.strip_prefix(word)
                .is_some_and(|rest| rest.starts_with(['/', '-', '_']))
        });
    let is_numbered = {
        let bare = low.strip_prefix('v').unwrap_or(&low);
        let bare = bare.strip_suffix("-stable").unwrap_or(bare);
        let parts: Vec<&str> = bare.split('.').collect();
        parts.len() >= 2
            && parts.iter().enumerate().all(|(at, part)| {
                (!part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
                    || (at > 0 && *part == "x")
            })
    };
    has_digit && (is_named || is_numbered)
}

async fn versions(
    repo: &Repo,
    refs: &Refs,
    stages: &[String],
    tags: &[crate::version::Tag],
    evidence: &mut Vec<String>,
) -> Result<Versions, GitError> {
    let Some((prefix, all)) = series(tags) else {
        return Ok(Versions::default());
    };
    let recent = &all[..all.len().min(RECENT_VERSIONS)];
    let newest = &recent[0].1.name;
    let mut best: Option<(&String, usize)> = None;
    for stage in stages {
        let Some(tip) = tip(repo, refs, stage) else {
            continue;
        };
        let merged = format!("--merged={tip}");
        let text = repo
            .ask(&[
                "for-each-ref",
                &merged,
                "--format=%(refname:strip=2)",
                "refs/tags",
            ])
            .await?;
        let on: std::collections::HashSet<&str> = text.lines().collect();
        let count = recent
            .iter()
            .filter(|(_, tag)| on.contains(tag.name.as_str()))
            .count();
        // A later stage wins a tie: what is there went through the ones before.
        if count > 0 && best.is_none_or(|(_, most)| count >= most) {
            best = Some((stage, count));
        }
    }
    let total = recent.len();
    evidence.push(match best {
        Some((stage, count)) => format!(
            "Versions are tags such as {newest}; {count} of the newest {total} are on {stage}."
        ),
        None => format!("Versions are tags such as {newest}; they are on no long-lived branch."),
    });
    Ok(Versions {
        from: VersionSource::Tags,
        branch: best.map(|(stage, _)| stage.clone()),
        pattern: Some(format!("{prefix}{{version}}")),
    })
}

/// The beginnings that branches here share, the most used first.
fn names_in_use(names: &[&str], stages: &[String]) -> Vec<NameTemplate> {
    let mut starts: BTreeMap<&str, usize> = BTreeMap::new();
    for name in names {
        if stages.iter().any(|stage| stage == name) || is_release(name) {
            continue;
        }
        if let Some((start, _)) = name.split_once('/') {
            *starts.entry(start).or_default() += 1;
        }
    }
    let mut starts: Vec<_> = starts
        .into_iter()
        .filter(|(_, count)| *count >= 2)
        .collect();
    starts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let templates = starts.iter().take(5).map(|(start, _)| NameTemplate {
        label: (*start).to_owned(),
        // Braces in a branch name are legal and would read as a field.
        template: format!("{}/{{text}}", start.replace(['{', '}'], "")),
    });
    let templates: Vec<_> = templates.collect();
    if templates.is_empty() {
        usual_names()
    } else {
        templates
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_source_of_a_merge_is_read() {
        assert_eq!(source_of("Merge branch 'test' into 'main'"), Some("test"));
        assert_eq!(source_of("Merge branch 'feature/a'"), Some("feature/a"));
        assert_eq!(
            source_of("Merge remote-tracking branch 'origin/dev' into x"),
            Some("dev")
        );
        assert_eq!(
            source_of("Merge pull request #7 from someone/fix/a"),
            Some("fix/a")
        );
        assert_eq!(
            source_of("Merge branch 'dev' of git.example.com:a/b into dev"),
            None
        );
        assert_eq!(source_of("Add a button"), None);
    }

    #[test]
    fn usual_names_have_an_order() {
        let stages = |names: &[&str], main| long_lived(names, main).join(" ");
        assert_eq!(
            stages(&["main", "test", "dev", "x"], "main"),
            "dev test main"
        );
        assert_eq!(
            stages(&["main", "staging", "production"], "main"),
            "main staging production"
        );
        assert_eq!(stages(&["develop", "master"], "master"), "develop master");
        assert_eq!(stages(&["dev", "main", "test"], "dev"), "dev test main");
        assert_eq!(stages(&["dev"], "dev"), "dev");
        assert_eq!(stages(&[], "main"), "main");
    }

    #[test]
    fn releases_are_told_from_other_branches() {
        for yes in [
            "release/1.4",
            "release-2",
            "1.x",
            "v2.3-stable",
            "releases/2024.1",
        ] {
            assert!(is_release(yes), "{yes}");
        }
        for no in ["release-notes", "feature/1.4", "main", "x", "fix-1.2"] {
            assert!(!is_release(no), "{no}");
        }
    }
}
