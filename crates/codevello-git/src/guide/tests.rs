use super::*;

const TRUNK: usize = 2;

fn strategy(at: usize) -> Strategy {
    presets("main", None).remove(at)
}

fn consumer(project: &str, takes: Takes) -> Consumer {
    Consumer {
        project: project.to_owned(),
        folder: format!("/work/{project}"),
        what: "component build".to_owned(),
        takes,
        usage: format!("component|.gitlab-ci.yml|{project}"),
    }
}

fn unseen() -> Server {
    Server::Unseen("You are not signed in.".to_owned())
}

/// A server where the user has this role and `main` this rule for a push.
fn seen(may_set: Option<bool>, push: &str) -> Server {
    Server::Seen(Protection {
        url: "https://git.example.com/platform/ci-modules".to_owned(),
        may_set,
        branches: vec![BranchRule {
            name: "main".to_owned(),
            protected: true,
            push: Some(push.to_owned()),
            merge: Some("Developers + Maintainers".to_owned()),
            force_push: false,
        }],
        tags: Some(false),
        unknown: None,
    })
}

fn component(consumers: Vec<Consumer>, server: Server) -> Situation {
    Situation {
        git: GitFacts {
            main: "main".to_owned(),
            strategy: strategy(TRUNK),
            origin: Origin::Guessed,
            branches: vec!["main".to_owned()],
            newest: Some("1.4.0".to_owned()),
            unreleased: 0,
        },
        shared: Some(true),
        looks_shared: true,
        consumers,
        server,
    }
}

fn ids(plan: &GuidePlan) -> Vec<&str> {
    let steps = plan.steps.iter();
    steps
        .map(|step| step.id.split(':').next().unwrap_or_default())
        .collect()
}

fn step<'a>(plan: &'a GuidePlan, id: &str) -> &'a GuideStep {
    let mut steps = plan.steps.iter();
    steps.find(|step| step.id.starts_with(id)).unwrap()
}

#[test]
fn a_component_moves_its_users_before_it_protects_anything() {
    let consumers = vec![
        consumer("platform/app", Takes::Branch("main".to_owned())),
        consumer("platform/shop", Takes::Branch("main".to_owned())),
        consumer("platform/docs", Takes::Releases),
        consumer("platform/site", Takes::Fixed),
    ];
    let situation = component(consumers, seen(Some(true), "Maintainers"));
    let plan = plan(&situation, &Answers::default(), None, &[]);
    assert_eq!(plan.choice, "versions");
    assert_eq!(
        ids(&plan),
        [
            "look",
            "ask",
            "version",
            "save",
            "move",
            "move",
            "protectTags",
            "protectMain"
        ]
    );
    let following = plan.now.iter().find(|fact| fact.id == "following").unwrap();
    assert_eq!(following.evidence, ["platform/app", "platform/shop"]);
    for id in ["moving", "fixed"] {
        let fact = plan.now.iter().find(|fact| fact.id == id).unwrap();
        assert_eq!(fact.evidence.len(), 1);
    }

    let moved = step(&plan, "move:platform/app");
    let action = moved.action.as_ref().unwrap();
    assert_eq!(action["to"], "1.4.0");
    assert_eq!(moved.folder.as_deref(), Some("/work/platform/app"));
    assert!(moved.affects.contains("platform/app"));
    let last = step(&plan, "protectMain");
    assert_eq!(last.after.len(), 3, "both moves and the question: {last:?}");
    assert_eq!(last.state, StepState::Todo);
    assert!(last
        .url
        .as_ref()
        .unwrap()
        .contains("/-/settings/repository#"));
    assert!(last.affects.contains("notice nothing"));
    // Nothing on the server is offered as an action.
    assert!(last.action.is_none() && step(&plan, "protectTags").action.is_none());
}

#[test]
fn nobody_is_moved_to_a_version_that_lacks_what_they_have() {
    let mut situation = component(
        vec![consumer("platform/app", Takes::Branch("main".to_owned()))],
        unseen(),
    );
    situation.git.unreleased = 3;
    let behind = plan(&situation, &Answers::default(), None, &[]);
    assert_eq!(step(&behind, "version").state, StepState::Todo);
    let moved = step(&behind, "move:");
    assert!(moved.action.is_none());
    assert_eq!(moved.after, ["version"]);

    situation.git.newest = None;
    situation.git.unreleased = 0;
    let first = plan(&situation, &Answers::default(), None, &[]);
    let action = step(&first, "version").action.as_ref().unwrap();
    assert_eq!(action["name"], "1.0.0");
}

#[test]
fn who_may_not_set_a_rule_is_told_who_can() {
    let situation = |may_set| component(Vec::new(), seen(may_set, "Maintainers"));
    let state = |may_set| {
        let plan = plan(&situation(may_set), &Answers::default(), None, &[]);
        let step = step(&plan, "protectMain").clone();
        (step.state, step.who.is_some())
    };
    assert_eq!(state(Some(true)), (StepState::Todo, false));
    assert_eq!(state(Some(false)), (StepState::Others, true));
    assert_eq!(state(None), (StepState::Todo, true));
}

#[test]
fn enough_protection_is_done_and_what_is_enough_depends_on_the_answer() {
    let situation = component(Vec::new(), seen(Some(true), "No one"));
    let state = |review| {
        let answers = Answers {
            review: Some(review),
            ..Answers::default()
        };
        step(&plan(&situation, &answers, None, &[]), "protectMain").state
    };
    assert_eq!(state(Review::Own), StepState::Done);
    assert_eq!(state(Review::Others), StepState::Todo);
}

#[test]
fn what_cannot_be_seen_is_said_and_only_that_can_be_ticked_off() {
    let situation = component(Vec::new(), unseen());
    let done = ["ask", "protectMain", "save"].map(str::to_owned);
    let plan = plan(&situation, &Answers::default(), None, &done);
    assert_eq!(step(&plan, "ask").state, StepState::Done);
    let main = step(&plan, "protectMain");
    assert_eq!(
        (main.state, main.certainty),
        (StepState::Done, Certainty::Stated)
    );
    // Whether a strategy is saved is known here, whatever the user says.
    assert_eq!(step(&plan, "save").state, StepState::Todo);
    assert_eq!(plan.unseen.len(), 2, "{:?}", plan.unseen);
}

#[test]
fn nothing_has_to_change() {
    let situation = component(Vec::new(), unseen());
    let as_is = plan(&situation, &Answers::default(), Some("asIs"), &[]);
    assert!(as_is.steps.is_empty());
    assert_eq!(as_is.options[0].id, "asIs");
    assert!(as_is.options[0].strategy.is_none());
}

#[test]
fn few_questions_and_two_or_three_ways() {
    let mut situation = component(Vec::new(), unseen());
    for shared in [None, Some(true), Some(false)] {
        situation.shared = shared;
        for old in [YesNo::Yes, YesNo::No] {
            for try_out in [TryOut::None, TryOut::One, TryOut::Two] {
                let answers = Answers {
                    old_versions: Some(old),
                    try_out: Some(try_out),
                    ..Answers::default()
                };
                let plan = plan(&situation, &answers, None, &[]);
                assert!(plan.questions.len() <= 3);
                assert!((2..=3).contains(&plan.options.len()), "{:?}", plan.options);
                let suggested = plan.options.iter().filter(|one| one.suggested);
                assert_eq!(suggested.count(), 1, "{answers:?}");
                for one in &plan.options {
                    let strategy = one.strategy.as_ref();
                    assert_eq!(strategy.map(Strategy::check), strategy.map(|_| Ok(())));
                }
            }
        }
    }
}

#[test]
fn an_application_gets_the_branches_it_lacks_and_no_versions() {
    let mut situation = component(Vec::new(), seen(Some(true), "Maintainers"));
    situation.shared = Some(false);
    let answers = Answers {
        try_out: Some(TryOut::Two),
        ..Answers::default()
    };
    let plan = plan(&situation, &answers, None, &[]);
    assert_eq!(plan.choice, "stages");
    assert_eq!(
        ids(&plan),
        [
            "branch",
            "branch",
            "save",
            "protect",
            "protect",
            "protectMain"
        ]
    );
    let action = step(&plan, "branch:dev").action.as_ref().unwrap();
    assert_eq!(
        (&action["text"], &action["from"]),
        (&json!("dev"), &json!("main"))
    );
}
