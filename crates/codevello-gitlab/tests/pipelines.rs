//! Suggestions, explanations and findings over several repositories.

mod support;

use codevello_gitlab::check::{check, Severity};
use codevello_gitlab::complete::opens_by_itself;
use support::{commit, git, repo, write, World, STOREFRONT};

const ENTRY: &str = "shop/storefront/.gitlab-ci.yml";

fn with(more: &str) -> String {
    format!("{STOREFRONT}\n{more}")
}

fn has(labels: &[String], wanted: &[&str]) {
    for wanted in wanted {
        assert!(
            labels.iter().any(|label| label == wanted),
            "{wanted} in {labels:?}"
        );
    }
}

fn lacks(labels: &[String], unwanted: &[&str]) {
    for unwanted in unwanted {
        assert!(
            !labels.iter().any(|label| label == unwanted),
            "{unwanted} in {labels:?}"
        );
    }
}

#[test]
fn extends_offers_templates_of_every_included_file() {
    let mut world = World::new();
    let text = with("smoke:\n  extends: |\n");
    let labels = world.labels(ENTRY, &text);
    assert_eq!(
        labels[..3],
        [".build", ".python", ".python-test"],
        "templates first"
    );
    has(&labels, &["package", "deploy-staging"]);
    lacks(&labels, &["smoke", ".python-audit"]);

    let items = world.suggestions(ENTRY, &text);
    let python = items.iter().find(|item| item.label == ".python").unwrap();
    assert_eq!(python.detail, "platform/ci-modules python.yml:8");
    assert!(
        python
            .about
            .starts_with("Installs the packages a project names."),
        "{}",
        python.about
    );
    // Half a word, a list, and a list in brackets.
    for text in [
        "extends: .py|",
        "extends:\n    - .build\n    - .p|",
        "extends: [.build, .p|",
    ] {
        let text = with(&format!("smoke:\n  {text}\n"));
        has(&world.labels(ENTRY, &text), &[".python"]);
        assert!(
            world.choose(ENTRY, &text, ".python").contains(".python\n"),
            "{text}"
        );
    }
    let bracket = with("smoke:\n  extends: [.build, |]\n");
    lacks(&world.labels(ENTRY, &bracket), &[".build"]);
}

#[test]
fn a_job_that_is_built_on_this_one_is_no_base_for_it() {
    let mut world = World::new();
    let text = "a:\n  extends: |\nb:\n  extends: a\n";
    lacks(&world.labels(ENTRY, text), &["a", "b"]);
}

#[test]
fn needs_and_stages_offer_what_can_run() {
    let mut world = World::new();
    let labels = world.labels(ENTRY, &with("smoke:\n  needs:\n    - |\n"));
    has(&labels, &["package", "unit", "deploy-staging", "job"]);
    lacks(&labels, &[".build", "smoke"]);
    let labels = world.labels(ENTRY, &with("smoke:\n  needs: [{job: |\n"));
    has(&labels, &["package"]);
    let stages = world.labels(ENTRY, &with("smoke:\n  stage: |\n"));
    assert_eq!(stages, ["build", "test", "deploy", ".pre", ".post"]);
    let chosen = world.choose(ENTRY, &with("smoke:\n  stage:|\n"), "test");
    assert!(chosen.ends_with("  stage: test\n"), "{chosen}");
}

#[test]
fn includes_offer_projects_files_and_inputs() {
    let mut world = World::new();
    let labels = world.labels(ENTRY, "include:\n  - local: |\n");
    assert_eq!(labels, ["ci/build.yml"]);
    let labels = world.labels(ENTRY, "include:\n  - project: |\n");
    assert_eq!(
        labels,
        [
            "platform/ci-modules",
            "platform/tools/components",
            "shop/payments"
        ]
    );
    let labels = world.labels(
        ENTRY,
        "include:\n  - project: platform/ci-modules\n    file: |\n",
    );
    assert_eq!(labels, ["/deploy.yml", "/python.yml"]);
    let labels = world.labels(
        ENTRY,
        "include:\n  - project: platform/ci-modules\n    file:\n      - /py|\n",
    );
    has(&labels, &["/python.yml"]);
    let labels = world.labels(
        ENTRY,
        "include:\n  - project: platform/ci-modules\n    ref: |\n",
    );
    assert_eq!(labels, ["v1.1.0", "v1.0.0", "main"]);

    // The inputs are those of the version that is asked for.
    let inputs = |tag: &str| {
        format!("include:\n  - project: platform/ci-modules\n    ref: {tag}\n    file: /deploy.yml\n    inputs:\n      |\n")
    };
    let labels = world.labels(ENTRY, &inputs("v1.0.0"));
    assert_eq!(
        labels,
        ["environment", "dry-run", "replicas"],
        "required ones first"
    );
    has(&world.labels(ENTRY, &inputs("main")), &["region"]);
    let value = inputs("v1.0.0").replace("      |", "      environment: |");
    assert_eq!(world.labels(ENTRY, &value), ["staging", "production"]);
}

#[test]
fn components_come_with_address_and_newest_version() {
    let mut world = World::new();
    let text = "include:\n  - component: |\n";
    let labels = world.labels(ENTRY, text);
    assert_eq!(
        labels,
        [
            "platform/tools/components/lint",
            "platform/tools/components/scan"
        ]
    );
    let chosen = world.choose(ENTRY, text, "platform/tools/components/scan");
    assert_eq!(
        chosen,
        "include:\n  - component: $CI_SERVER_FQDN/platform/tools/components/scan@2.3.0\n"
    );
    let used = chosen.replace("2.3.0\n", "2\n    inputs:\n      |\n");
    assert_eq!(world.labels(ENTRY, &used), ["stage"]);
    let jobs = chosen + "\nx:\n  script: [y]\n  needs: [|]\n";
    has(&world.labels(ENTRY, &jobs), &["lint"]);
}

#[test]
fn variables_come_from_all_files_and_never_show_a_secret() {
    let mut world = World::new();
    world.settings(r#"{"variables": {"DEPLOY_HOST": "The machine to deploy to"}}"#);
    let text = STOREFRONT.replace(
        "    TARGET: web\n",
        "    TARGET: web\n  after_script:\n    - echo $|\n",
    );
    let items = world.suggestions(ENTRY, &text);
    let labels: Vec<_> = items.iter().map(|item| item.label.clone()).collect();
    has(
        &labels,
        &[
            "TARGET",
            "APP",
            "PIP_CACHE_DIR",
            "DEPLOY_HOST",
            "CI_COMMIT_SHA",
        ],
    );
    lacks(&labels, &["PYTHONUNBUFFERED"]);
    let place = |name: &str| labels.iter().position(|label| label == name).unwrap();
    assert!(place("TARGET") < place("APP") && place("APP") < place("CI_COMMIT_SHA"));
    let password = &items[place("REGISTRY_PASSWORD")];
    assert!(!format!("{password:?}").contains("hunter2"), "{password:?}");
    assert!(password.about.contains("(hidden)"));

    let braced = STOREFRONT.replace("TARGET: web", "TARGET: ${AP|");
    assert!(world
        .choose(ENTRY, &braced, "APP")
        .contains("TARGET: ${APP}\n"));
    let hover = world
        .hover(
            ENTRY,
            &STOREFRONT.replace("TARGET: web", "TARGET: x$REGISTRY_PASS|WORD"),
        )
        .unwrap();
    assert!(
        hover.contains("(hidden)") && !hover.contains("hunter2"),
        "{hover}"
    );
}

#[test]
fn keywords_fit_their_place_and_bring_their_form() {
    let mut world = World::new();
    let labels = world.labels(ENTRY, "build:\n  script: x\n  |\n");
    has(&labels, &["extends", "image", "needs"]);
    lacks(&labels, &["script", "stages", "include"]);
    has(
        &world.labels(ENTRY, "a: {script: x}\n|\n"),
        &["include", "stages", "workflow"],
    );
    lacks(&world.labels(ENTRY, "a: {script: x}\n|\n"), &["spec"]);
    has(&world.labels(ENTRY, "|"), &["spec"]);
    let chosen = world.choose(ENTRY, "a:\n  art|\n", "artifacts");
    assert_eq!(
        chosen, "a:\n  artifacts:\n  \n",
        "the editor adds the indentation of the line"
    );
    let chosen = world.choose(ENTRY, "a:\n  rules:\n    - va|\n", "variables");
    assert_eq!(chosen, "a:\n  rules:\n    - variables:\n    \n");
    assert_eq!(
        world.choose(ENTRY, "a:\n  im|age: x\n", "image"),
        "a:\n  image: x\n"
    );
    assert_eq!(
        world.labels(ENTRY, "a:\n  cache:\n    policy: |\n"),
        ["pull-push", "pull", "push"]
    );
    has(
        &world.labels(
            ENTRY,
            "a:\n  rules:\n    - if: $CI_PIPELINE_SOURCE == \"|\"\n",
        ),
        &["merge_request_event"],
    );

    world.settings(r#"{"keywords": false, "predefinedVariables": false}"#);
    assert_eq!(world.labels(ENTRY, "build:\n  |\n"), [""; 0]);
    lacks(
        &world.labels(ENTRY, "a:\n  script: echo $|\n"),
        &["CI_COMMIT_SHA"],
    );
    has(&world.labels(ENTRY, "a:\n  stage: |\n"), &["build"]);
}

#[test]
fn a_job_from_elsewhere_can_be_changed_by_name() {
    let mut world = World::new();
    let labels = world.labels(ENTRY, &with("dep|"));
    has(&labels, &["deploy-staging"]);
    lacks(&labels, &["package"]);
}

#[test]
fn references_offer_job_and_key() {
    let mut world = World::new();
    let labels = world.labels(ENTRY, &with("smoke:\n  script:\n    - !reference [|\n"));
    has(&labels, &[".python", "variables"]);
    let labels = world.labels(
        ENTRY,
        &with("smoke:\n  script:\n    - !reference [.python-test, |]\n"),
    );
    has(&labels, &["before_script", "script", "stage"]);
    let hover = world.hover(
        ENTRY,
        &with("smoke:\n  script:\n    - !reference [.python-test, before_|script]\n"),
    );
    assert!(hover.unwrap().contains("- pip install -r requirements.txt"));
}

#[test]
fn nothing_is_suggested_in_comments_and_scripts() {
    let mut world = World::new();
    for text in [
        "# |",
        "a:\n  script:\n    - |\n      ec|\n"
            .replacen("- |", "- >", 1)
            .as_str(),
        "a:\n  script: [x]|\n",
    ] {
        assert_eq!(world.labels(ENTRY, text), [""; 0], "{text}");
    }
}

#[test]
fn a_job_is_shown_as_it_ends_up_with_the_place_of_every_value() {
    let mut world = World::new();
    let hover = world
        .hover(ENTRY, &STOREFRONT.replace("unit:", "un|it:"))
        .unwrap();
    let expected = "\
Built on `.python-test`, `.python`

```yaml
unit:
  image: registry.example.com/python:3.12  # platform/ci-modules python.yml:9
  before_script:                           # platform/ci-modules python.yml:10
    - pip install -r requirements.txt
  variables:                               # platform/ci-modules python.yml:12
    PYTHONUNBUFFERED: \"1\"                  # platform/ci-modules python.yml:13
  stage: test                              # platform/ci-modules python.yml:17
  script:                                  # platform/ci-modules python.yml:18
    - pytest
  needs:                                   # .gitlab-ci.yml:24
    - package
```";
    assert!(hover.contains(expected), "{hover}");
}

/// An editor shows this text as Markdown, where a picture is fetched from wherever it is.
#[test]
fn a_name_in_a_file_brings_no_markdown_into_an_explanation() {
    let mut world = World::new();
    let hover = world
        .hover(
            ENTRY,
            "include:\n  - project: 'a` ![x](https://example.com/x.png) `b'\n    file: /ho|me.yml\n",
        )
        .unwrap();
    assert!(
        hover.contains("`` a` ![x](https://example.com/x.png) `b ``"),
        "{hover}"
    );
}

#[test]
fn hovering_explains_keywords_stages_and_files() {
    let mut world = World::new();
    let keyword = world
        .hover(ENTRY, &STOREFRONT.replace("needs:", "ne|eds:"))
        .unwrap();
    assert!(
        keyword.contains("https://docs.gitlab.com/ci/yaml/#needs"),
        "{keyword}"
    );
    let stage = world
        .hover(ENTRY, &STOREFRONT.replace("[build, test", "[build, te|st"))
        .unwrap();
    assert!(
        stage.contains("build → **test** → deploy") && stage.contains("`unit`"),
        "{stage}"
    );
    let file = world
        .hover(ENTRY, &STOREFRONT.replacen("/python", "/pyth|on", 1))
        .unwrap();
    assert!(
        file.contains("at `v1.0.0`, as last fetched") && file.contains("Jobs for Python projects"),
        "{file}"
    );
    let input = world
        .hover(
            ENTRY,
            &STOREFRONT.replace("environment: st", "environ|ment: st"),
        )
        .unwrap();
    assert!(
        input.contains("Where to deploy to") && input.contains("required"),
        "{input}"
    );
}

#[test]
fn definitions_lead_into_other_repositories() {
    let mut world = World::new();
    let found = world.definitions(ENTRY, &STOREFRONT.replace(".python-test", ".python-te|st"));
    assert_eq!(found, [".python-test:"]);
    let found = world.definitions(ENTRY, &STOREFRONT.replace("[package]", "[pack|age]"));
    assert_eq!(found, ["package:"]);
    let found = world.definitions(
        ENTRY,
        &STOREFRONT.replace("environment: st", "environ|ment: st"),
    );
    assert_eq!(found, ["environment:"]);
    let found = world.definitions(
        ENTRY,
        &STOREFRONT.replacen("/python.yml", "/python|.yml", 1),
    );
    assert_eq!(found, ["# Jobs for Python projects."]);
}

#[test]
fn a_correct_pipeline_has_no_findings() {
    let mut world = World::new();
    assert_eq!(world.findings(ENTRY, STOREFRONT), [""; 0]);
}

#[test]
fn what_is_certain_to_fail_is_found() {
    let mut world = World::new();
    let cases = [
        ("x:\n  extends: .bild\n", "unknown-job: .bild"),
        (
            "x:\n  script: [y]\n  needs: [nope]\n",
            "unknown-needs: nope",
        ),
        (
            "x:\n  script: [y]\n  needs: [.build]\n",
            "unknown-needs: .build",
        ),
        ("x:\n  script: [y]\n  stage: tset\n", "unknown-stage: tset"),
        (
            "x:\n  script: [y]\n  stage: build\n  needs: [unit]\n",
            "needs-later-stage: unit",
        ),
        ("x:\n  image: y\n", "job-without-script: x"),
        (
            "x:\n  scirpt: [y]\n  script: [z]\n",
            "keyword-spelling: scirpt",
        ),
        (
            "x:\n  script:\n    - !reference [.python, scripts]\n",
            "unknown-reference: !reference [.python, scripts]",
        ),
        ("x:\n  extends: z\nz:\n  extends: x\n", "extends-circle: z"),
        ("package:\n  script: [y]\n", "duplicate-key: package"),
    ];
    for (more, expected) in cases {
        let found = world.findings(ENTRY, &with(more));
        assert!(
            found.iter().any(|found| found == expected),
            "{expected} in {found:?}"
        );
    }
    let cases = [
        ("include: /ci/none.yml\n", "include-not-found: /ci/none.yml"),
        ("include: ../other.yml\n", "include-not-found: ../other.yml"),
        ("include:\n  - project: platform/ci-modules\n    ref: v1.0.0\n    file: /none.yml\n", "include-not-found: /none.yml"),
        ("include:\n  - project: platform/ci-modules\n    ref: v1.0.0\n    file: /deploy.yml\n", "input-missing: /deploy.yml"),
        ("include:\n  - project: platform/ci-modules\n    ref: v1.0.0\n    file: /deploy.yml\n    inputs: {environment: prod}\n", "input-value: prod"),
        ("include:\n  - project: platform/ci-modules\n    ref: v1.0.0\n    file: /deploy.yml\n    inputs: {environment: staging, replica: 1}\n", "input-unknown: replica"),
    ];
    for (text, expected) in cases {
        assert_eq!(world.findings(ENTRY, text), [expected], "{text}");
    }
}

/// Everything here may be right in GitLab, so nothing may be called wrong.
#[test]
fn what_cannot_be_seen_is_no_error() {
    let mut world = World::new();
    let job = "x:\n  extends: .unseen\n  stage: unseen\n  needs: [unseen]\n";
    let includes = [
        "  - project: elsewhere/ci\n    file: /x.yml\n",
        "  - remote: https://example.com/x.yml\n",
        "  - template: Jobs/Build.gitlab-ci.yml\n",
        "  - project: platform/ci-modules\n    ref: v9.9.9\n    file: /python.yml\n",
        "  - project: $MODULES\n    file: /python.yml\n",
        "  - component: $CI_SERVER_FQDN/platform/none/x@1.0\n",
        "  - component: other.example.com/platform/tools/components/lint@2.3.0\n",
    ];
    for include in includes {
        let (view, _) = world.open(ENTRY, &format!("include:\n{include}{job}"));
        let findings = check(&mut world.workspace, &view);
        assert_eq!(findings.len(), 1, "{include} {findings:?}");
        assert_eq!(
            (findings[0].severity, findings[0].code),
            (Severity::Note, "include-not-read"),
            "{include}"
        );
    }
    // A file for others to include may use what they bring.
    assert_eq!(
        world.findings("platform/ci-modules/python.yml", job),
        [""; 0]
    );
    // A file that is only included if it exists.
    let conditional = "include:\n  - local: /none.yml\n    rules:\n      - exists: [none.yml]\nx:\n  script: [y]\n";
    assert_eq!(world.findings(ENTRY, conditional), [""; 0]);
    let correct = "x:\n  script: [y]\n  needs:\n    - {job: gone, optional: true}\n    - {project: a/b, job: c, ref: main, artifacts: true}\n    - {pipeline: $UP, job: d}\n";
    assert_eq!(world.findings(ENTRY, correct), [""; 0]);
}

#[test]
fn images_of_other_repositories_are_offered() {
    let mut world = World::new();
    let text = "x:\n  script: [y]\n  image: |\n";
    let items = world.suggestions(ENTRY, text);
    let labels: Vec<_> = items.iter().map(|item| item.label.as_str()).collect();
    // One with a variable nobody knows here is of no use here.
    assert_eq!(
        labels,
        [
            "registry.example.com/python:3.12",
            "postgres:16",
            "registry.example.com/deployer:1"
        ]
    );
    assert_eq!(items[0].detail, "used in 2 repositories");
    assert!(
        items[1].about.contains("shop/payments .gitlab-ci.yml:7"),
        "{}",
        items[1].about
    );
    let named = "x:\n  script: [y]\n  services:\n    - name: post|\n";
    has(&world.labels(ENTRY, named), &["postgres:16"]);
    world.settings(r#"{"registries": ["registry.example.com"]}"#);
    lacks(&world.labels(ENTRY, text), &["postgres:16"]);
}

#[test]
fn an_image_outside_the_registries_is_only_found_where_they_are_named() {
    let mut world = World::new();
    let text =
        "x:\n  script: [y]\n  image: python:3.12\n  services: [$DB, registry.example.com/db:1]\n";
    assert_eq!(world.findings(ENTRY, text), [""; 0]);
    world.settings(r#"{"registries": ["registry.example.com"]}"#);
    assert_eq!(
        world.findings(ENTRY, text),
        ["image-not-reachable: python:3.12"]
    );
    world.settings(r#"{"registries": ["registry.example.com", "docker.io"]}"#);
    assert_eq!(world.findings(ENTRY, text), [""; 0]);
}

#[test]
fn a_check_can_be_switched_off() {
    let mut world = World::new();
    world.settings(r#"{"disabledChecks": ["unknown-stage"]}"#);
    assert_eq!(
        world.findings(ENTRY, "x:\n  script: [y]\n  stage: nope\n"),
        [""; 0]
    );
}

#[test]
fn a_module_sees_the_pipeline_it_is_part_of() {
    let mut world = World::new();
    let module = "shop/storefront/ci/build.yml";
    let labels = world.labels(module, ".build:\n  stage: build\n  extends: |\n");
    has(&labels, &[".python"]);
    lacks(&labels, &["package"]);
    let labels = world.labels(module, ".build:\n  script: echo $|\n");
    has(&labels, &["APP"]);
}

#[test]
fn a_module_with_inputs_offers_them() {
    let mut world = World::new();
    let text = support::DEPLOY.replace("--to $[[ inputs.environment ]]", "--to $[[ |");
    let path = "platform/ci-modules/deploy.yml";
    has(
        &world.labels(path, &text),
        &["environment", "dry-run", "replicas"],
    );
    assert!(world
        .choose(path, &text, "environment")
        .contains("--to $[[ inputs.environment ]] --rep"));
    let header = support::DEPLOY.replace("      type: number\n", "      type: |\n");
    assert_eq!(
        world.labels(path, &header),
        ["string", "number", "boolean", "array"]
    );
}

#[test]
fn only_pipeline_files_are_looked_at() {
    let mut world = World::new();
    let cases = [
        (
            "shop/storefront/compose.yml",
            "services:\n  web:\n    extends: x\n",
            false,
        ),
        (
            "shop/storefront/k8s.yml",
            "apiVersion: v1\nkind: Pod\nspec:\n  inputs: 1\n",
            false,
        ),
        ("shop/storefront/values.yml", "a: 1\n", false),
        ("shop/storefront/jobs.yml", "a:\n  script: x\n", true),
        ("shop/storefront/x.gitlab-ci.yml", "", true),
    ];
    for (path, text, expected) in cases {
        let path = world.path(path);
        world.workspace.files.open(path.clone(), text.to_owned());
        assert_eq!(world.workspace.view(&path).is_some(), expected, "{path:?}");
    }
}

#[test]
fn a_folder_can_be_named_by_hand() {
    let mut world = World::new();
    let text = "include:\n  - project: legacy/odd\n    file: /jobs.yml\nx:\n  extends: |\n";
    lacks(&world.labels(ENTRY, text), &[".odd"]);
    world.settings(r#"{"projects": {"legacy/odd": "ROOT/shop/unnamed"}, "variables": {"ODD": {"value": "legacy/odd"}}}"#);
    has(&world.labels(ENTRY, text), &[".odd"]);
    let by_variable = text.replace("project: legacy/odd", "project: $ODD");
    has(&world.labels(ENTRY, &by_variable), &[".odd"]);
}

#[test]
fn a_checkout_on_another_branch_is_read_at_the_default_one() {
    let mut world = World::new();
    let modules = world.path("platform/ci-modules");
    git(&modules, &["switch", "--quiet", "--create", "wip"]);
    write(&modules, &[("python.yml", ".unfinished:\n  script: [x]\n")]);
    world.discover();
    let text =
        "include:\n  - project: platform/ci-modules\n    file: /python.yml\nx:\n  extends: |\n";
    let labels = world.labels(ENTRY, text);
    has(&labels, &[".python-audit"]);
    lacks(&labels, &[".unfinished"]);
    // Asked for by name, the branch is taken as it is in the folder.
    let labels = world.labels(ENTRY, &text.replace("    file", "    ref: wip\n    file"));
    has(&labels, &[".unfinished"]);
}

#[test]
fn a_worktree_counts_as_its_repository() {
    let mut world = World::new();
    let modules = world.path("platform/ci-modules");
    let tree = world.path("").join("trees").join("next");
    git(
        &modules,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "next",
            tree.to_str().unwrap(),
        ],
    );
    write(&tree, &[("python.yml", ".next:\n  script: [x]\n")]);
    world.discover();
    let text = "include:\n  - project: platform/ci-modules\n    ref: next\n    file: /python.yml\nx:\n  extends: |\n";
    has(&world.labels(ENTRY, text), &[".next"]);
    let labels = world.labels(
        "trees/next/python.yml",
        ".next:\n  script: [x]\na:\n  extends: |\n",
    );
    has(&labels, &[".next"]);
}

#[test]
fn includes_in_a_circle_end() {
    let mut world = World::new();
    let shop = world.path("shop/storefront");
    write(
        &shop,
        &[
            ("a.yml", "include: b.yml\n.a:\n  script: [x]\n"),
            ("b.yml", "include: a.yml\n.b:\n  script: [x]\n"),
        ],
    );
    let text = "include: a.yml\nx:\n  extends: |\n";
    has(&world.labels(ENTRY, text), &[".a", ".b"]);
    let own = "include: .gitlab-ci.yml\nx:\n  script: [y]\n";
    assert_eq!(
        world.findings(ENTRY, own),
        ["include-not-found: .gitlab-ci.yml"]
    );
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_repository_is_not_followed() {
    let mut world = World::new();
    let secret = world.path("").join("outside.yml");
    std::fs::write(&secret, ".outside:\n  script: [x]\n").unwrap();
    let shop = world.path("shop/storefront");
    std::os::unix::fs::symlink(&secret, shop.join("link.yml")).unwrap();
    std::os::unix::fs::symlink("ci/build.yml", shop.join("inside.yml")).unwrap();
    let labels = world.labels(ENTRY, "include: [link.yml, inside.yml]\nx:\n  extends: |\n");
    has(&labels, &[".build"]);
    lacks(&labels, &[".outside"]);
}

/// Reading a commit must run nothing the repository names.
#[cfg(unix)]
#[test]
fn reading_a_repository_runs_none_of_its_programs() {
    let mut world = World::new();
    let modules = world.path("platform/ci-modules");
    let mark = world.path("").join("ran");
    let run = format!("touch {}", mark.display());
    write(
        &modules,
        &[(".gitattributes", "*.yml filter=evil diff=evil\n")],
    );
    commit(&modules, "Attributes");
    git(&modules, &["tag", "evil"]);
    for key in [
        "filter.evil.smudge",
        "filter.evil.clean",
        "diff.evil.textconv",
        "core.fsmonitor",
        "core.pager",
        "core.sshCommand",
    ] {
        git(&modules, &["config", key, &run]);
    }
    let _ = std::fs::remove_file(&mark);
    world.discover();
    let before = std::fs::read(modules.join(".git/index")).unwrap();
    let text = "include:\n  - project: platform/ci-modules\n    ref: evil\n    file: /python.yml\nx:\n  extends: |\n";
    has(&world.labels(ENTRY, text), &[".python"]);
    assert!(!mark.exists());
    assert_eq!(std::fs::read(modules.join(".git/index")).unwrap(), before);
}

#[test]
fn a_new_file_can_use_windows_line_ends() {
    let mut world = World::new();
    let text = with("smoke:\n  extends: .py|\n").replace('\n', "\r\n");
    let chosen = world.choose(ENTRY, &text, ".python");
    assert!(
        chosen.ends_with("smoke:\r\n  extends: .python\r\n"),
        "{chosen}"
    );
    assert_eq!(
        world.findings(ENTRY, &STOREFRONT.replace('\n', "\r\n")),
        [""; 0]
    );
}

/// Whatever is half written: an answer comes, and it replaces nothing but the word.
#[test]
fn every_place_in_a_file_can_be_asked_about() {
    let mut world = World::new();
    let text = with("\"x y\":\n  script:\n    - !reference [.python, script]\n    - echo ${APP} # ü\n  rules:\n    - {if: $A, when: never}\n");
    for (at, _) in text.char_indices() {
        for rest in [&text[at..], ""] {
            let text = format!("{}|{rest}", &text[..at]);
            for item in world.suggestions(ENTRY, &text) {
                assert!(item.start <= at && at <= item.end, "{item:?}");
                assert!(!text[item.start..at].contains('\n'), "{item:?}");
            }
            world.hover(ENTRY, &text);
            world.definitions(ENTRY, &text);
            world.findings(ENTRY, &text);
        }
    }
}

#[test]
fn another_server_with_the_same_project_is_not_mistaken_for_it() {
    let mut world = World::new();
    let copy = world.path("").join("copy");
    repo(
        &copy,
        "https://mirror.example.org/elsewhere/ci.git",
        &[("x.yml", ".x:\n  script: [y]\n")],
    );
    world.discover();
    let text = "include:\n  - project: elsewhere/ci\n    file: /x.yml\na:\n  extends: .none\n";
    assert_eq!(world.findings(ENTRY, text), ["include-not-read: /x.yml"]);
}

const COMPONENT: &str =
    "include:\n  - component: git.example.com/platform/tools/components/lint@2.3.0\n";

#[test]
fn inputs_are_offered_on_an_empty_line_and_values_right_behind_the_colon() {
    let mut world = World::new();
    write(
        &world.path("platform/tools/components"),
        &[(
            "templates/deploy.yml",
            "spec:\n  inputs:\n    a-note:\n      default: none\n    dry-run:\n      type: boolean\n      default: false\n    target:\n      options: [staging, production]\n    zone:\n---\nx:\n  script: [y]\n",
        )],
    );
    commit(&world.path("platform/tools/components"), "Deploy");
    git(&world.path("platform/tools/components"), &["tag", "2.4.0"]);
    let head = "include:\n  - component: $CI_SERVER_FQDN/platform/tools/components/deploy@2.4.0\n    inputs:\n";
    // Whether another extension explains the keywords makes no difference for inputs.
    for keywords in [true, false] {
        world.workspace.settings.keywords = keywords;
        let labels = world.labels(ENTRY, &format!("{head}      |\n"));
        assert_eq!(labels, ["target", "zone", "a-note", "dry-run"]);
        let labels = world.labels(ENTRY, &format!("{head}      target: staging\n      |\n"));
        assert_eq!(labels, ["zone", "a-note", "dry-run"]);
        let value = |world: &mut World, name: &str| {
            world.labels(ENTRY, &format!("{head}      {name}: |\n"))
        };
        assert_eq!(value(&mut world, "target"), ["staging", "production"]);
        assert_eq!(value(&mut world, "dry-run"), ["true", "false"]);
        assert_eq!(value(&mut world, "a-note"), ["none"]);
    }
    // A name that has values to choose from leads straight to them.
    let items = world.suggestions(ENTRY, &format!("{head}      |\n"));
    let again: Vec<_> = items.iter().map(|item| item.again).collect();
    assert_eq!(again, [true, false, true, true]);
}

#[test]
fn the_list_opens_by_itself_only_where_inputs_are_missing() {
    let mut world = World::new();
    let cases = [
        (format!("{COMPONENT}    inputs:\n      |\n"), true),
        (format!("{COMPONENT}    |\n"), false),
        ("x:\n  script:\n    - a\n    |\n".to_owned(), false),
        ("x:\n  script: [y]\n  inputs:\n    |\n".to_owned(), false),
        ("spec:\n  inputs:\n    |\n---\n".to_owned(), false),
    ];
    for (text, expected) in cases {
        let (view, at) = world.open(ENTRY, &text);
        assert_eq!(opens_by_itself(&view, at), expected, "{text}");
    }
}

#[test]
fn an_include_is_explained_at_its_key_its_address_and_its_inputs() {
    let mut world = World::new();
    let inputs = "    inputs:\n      stage: test\n";
    let text = format!("{COMPONENT}{inputs}");
    for keywords in [true, false] {
        world.workspace.settings.keywords = keywords;
        let mut at = |what: &str| {
            let place = text.find(what).unwrap() + 1;
            let marked = format!("{}|{}", &text[..place], &text[place..]);
            world.hover(ENTRY, &marked).unwrap_or_default()
        };
        for place in ["component:", "git.example.com"] {
            let shown = at(place);
            assert!(
                shown.starts_with("**lint** · component of `platform/tools/components`"),
                "{shown}"
            );
            assert!(shown.contains("Read at `2.3.0`"), "{shown}");
            assert!(shown.contains("Checks the style of the code"), "{shown}");
            assert!(
                shown.contains("- `stage` (string, `test` if not set)"),
                "{shown}"
            );
        }
        assert!(at("include:").contains("- Component `lint` at `2.3.0`"));
        assert!(at("inputs:").contains("- `stage` (string, `test` if not set)"));
        for place in ["stage:", "test"] {
            let shown = at(place);
            assert!(shown.starts_with("**stage** · string, optional"), "{shown}");
        }
        assert_eq!(at("include:").contains("GitLab documentation"), keywords);
    }
}
