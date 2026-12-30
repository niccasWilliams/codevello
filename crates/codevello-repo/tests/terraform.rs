//! The Terraform of a small made-up company: a platform team with modules and a network, and a
//! shop that uses both.
#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

use codevello_repo::{
    change_version, distance, environment, install, map, module, private_rules, private_templates,
    template as template_of, terraform, versions, Error, Index, Look, ModuleAnswer, NewVersion,
    Scope, Snapshot, To, Wanted, Ways,
};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

const SHOP: &str = r#"terraform {
  required_providers {
    azurerm = {
      source  = "hashicorp/azurerm"
      version = "~> 3.90" # keep me
    }
  }
  backend "azurerm" {
    container_name       = "state"
    storage_account_name = "shopstate"
    key                  = "shop-prod.tfstate"
  }
}
provider "azurerm" {
  features {}
}
module "database" {
  source  = "git.example.com/platform/database/azurerm"
  version = "1.0.0"
}
module "cache" {
  source = "git.example.com/platform/database/azurerm"
}
module "hub" {
  source = "git::https://ci:hidden-token@git.example.com/platform/tf-modules.git//network/hub?ref=v1.0.0"
}
module "web" {
  source = "../../modules/web"
}
data "terraform_remote_state" "network" {
  backend = "azurerm"
  config = {
    container_name       = "state"
    storage_account_name = "shopstate"
    key                  = "network.tfstate"
  }
}
data "terraform_remote_state" "dns" {
  backend = "http"
  config = {
    address = "https://git.example.com/api/v4/projects/platform%2Fdns/terraform/state/default"
  }
}
variable "api_token" {
  default = "hidden-default"
}
resource "azurerm_storage_account" "files" {
  resource_group_name = "rg-shop"
}
"#;
const NETWORK: &str = "terraform {\n  backend \"azurerm\" {\n    container_name       = \"state\"\n    storage_account_name = \"shopstate\"\n    key                  = \"network.tfstate\"\n  }\n}\nresource \"azurerm_virtual_network\" \"hub\" {}\n";

struct World {
    dir: TempDir,
    index: Index,
}

fn git(folder: &Path, arguments: &[&str]) {
    let nothing = folder.join("no-such-configuration");
    let run = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "core.autocrlf=false", "-c", "init.templateDir="])
        .args(arguments)
        .env("GIT_CONFIG_GLOBAL", &nothing)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{arguments:?}: {error}");
}

fn lock(version: &str) -> String {
    format!(
        "provider \"registry.terraform.io/hashicorp/azurerm\" {{\n  version = \"{version}\"\n}}\n"
    )
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let world = Self {
            dir,
            index: Index::default(),
        };
        let inputs = "variable \"name\" {}\nresource \"azurerm_mssql_server\" \"db\" {}\n";
        world.repo(
            "platform/terraform-azurerm-database",
            &[("main.tf", inputs)],
            &["v1.0.0", "v1.4.0"],
        );
        world.repo(
            "platform/tf-modules",
            &[("network/hub/main.tf", inputs)],
            &["v1.0.0", "v2.0.0"],
        );
        world.repo(
            "platform/network",
            &[
                ("main.tf", NETWORK),
                (".terraform.lock.hcl", &lock("4.12.0")),
            ],
            &[],
        );
        let http = "terraform {\n  backend \"http\" {}\n}\n";
        world.repo("platform/dns", &[("main.tf", http)], &[]);
        let pipeline = "plan:\n  script:\n    - cd envs/prod\n    - terraform plan\n  environment: prod\napply:\n  script:\n    - cd envs/prod\n    - terraform apply -auto-approve\n  environment: prod\n  when: manual\n";
        world.repo(
            "shop/infra",
            &[
                ("envs/prod/main.tf", SHOP),
                ("envs/prod/.terraform.lock.hcl", &lock("3.90.1")),
                ("modules/web/main.tf", inputs),
                (".gitlab-ci.yml", pipeline),
            ],
            &[],
        );
        world
    }

    fn folder(&self, project: &str) -> PathBuf {
        let work = dunce::canonicalize(self.dir.path()).unwrap().join("work");
        project.split('/').fold(work, |to, part| to.join(part))
    }

    fn repo(&self, project: &str, files: &[(&str, &str)], tags: &[&str]) {
        fs::create_dir_all(self.dir.path().join("work")).unwrap();
        let folder = self.folder(project);
        fs::create_dir_all(&folder).unwrap();
        git(&folder, &["init", "--quiet", "--initial-branch=main"]);
        let address = format!("git@git.example.com:{project}.git");
        git(&folder, &["remote", "add", "origin", &address]);
        for (path, text) in files {
            let path = folder.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        git(&folder, &["add", "."]);
        git(&folder, &["commit", "--quiet", "-m", "First"]);
        for tag in tags {
            git(&folder, &["tag", tag]);
        }
    }

    fn look(&self, project: &str) -> Snapshot {
        let look = Look {
            cwd: self.folder(project),
            folders: vec![dunce::canonicalize(self.dir.path()).unwrap().join("work")],
        };
        self.index.look(&look, &private_rules(self.dir.path()))
    }

    fn map(&self, project: &str, scope: Scope) -> Value {
        let private = private_rules(self.dir.path());
        json!(map(&self.index, &self.look(project), &private, scope, None))
    }
}

fn find(list: &Value, matches: impl Fn(&Value) -> bool) -> &Value {
    let list = list.as_array().unwrap();
    list.iter().find(|one| matches(one)).unwrap()
}

/// `from kind to`, without the server in front.
fn edges(map: &Value) -> Vec<String> {
    let short = |value: &Value| value.as_str().unwrap().replace("git.example.com/", "");
    let edges = map["edges"].as_array().unwrap().iter();
    edges
        .map(|one| {
            let (from, kind, to) = (short(&one["from"]), short(&one["kind"]), short(&one["to"]));
            format!("{from} {kind} {to}")
        })
        .collect()
}

#[test]
fn the_terraform_of_a_repository_is_answered_without_a_secret() {
    let world = World::new();
    let snapshot = world.look("shop/infra");
    let answer = json!(terraform(&snapshot));
    let stack = &answer["modules"][0];
    assert_eq!(stack["id"], "stack:git.example.com/shop/infra//envs/prod");
    assert_eq!(
        (&stack["role"], &stack["roleCertainty"]),
        (&json!("stack"), &json!("read"))
    );
    let environment = &stack["environments"][0];
    assert_eq!(environment["name"], "prod");
    assert_eq!(environment["certainty"], "read");
    assert_eq!(stack["backend"]["state"], "shop-prod.tfstate");
    assert_eq!(stack["groups"][0]["name"], "rg-shop");
    assert_eq!(stack["groups"][0]["types"][0]["holdsData"], true);
    let web = find(&stack["calls"], |one| one["name"] == "web");
    assert_eq!(web["module"], answer["modules"][1]["id"]);
    let database = find(&stack["calls"], |one| one["name"] == "database");
    let uses = json!(versions(&snapshot).uses);
    assert!(uses
        .as_array()
        .unwrap()
        .iter()
        .any(|one| one["id"] == database["use"]));
    let network = find(&stack["reads"], |one| one["name"] == "network");
    assert_eq!(network["stack"], "stack:git.example.com/platform/network");
    assert_eq!(network["certainty"], "read");
    let dns = find(&stack["reads"], |one| one["name"] == "dns");
    assert_eq!(dns["stack"], "stack:git.example.com/platform/dns");
    assert_eq!(dns["certainty"], "guessed");
    find(&answer["findings"], |one| one["id"] == "secret-in-default");
    let everything = format!(
        "{answer}{uses}{}",
        world.map("shop/infra", Scope::Repository)
    );
    for secret in ["hidden-token", "hidden-default"] {
        assert!(!everything.contains(secret), "{secret}");
    }
}

#[test]
fn a_plan_is_for_a_stack_and_delivers_nothing_to_it() {
    let world = World::new();
    let map = world.map("shop/infra", Scope::Repository);
    let jobs = map["works"]["stages"][0]["jobs"].as_array().unwrap();
    let job = |name: &str| find(&json!(jobs), |one| one["name"] == name).clone();
    let stack = "stack:git.example.com/shop/infra//envs/prod";
    let to_stack = |job: &Value| {
        let link = find(&job["links"], |one| one["to"] == stack).clone();
        (link["how"].clone(), link["certainty"].clone())
    };
    let plan = job("plan");
    assert_eq!(to_stack(&plan), (json!("plans"), json!("guessed")));
    assert_eq!(
        (plan.get("environment"), &plan["plans"]),
        (None, &json!("prod"))
    );
    assert_eq!(plan["does"], json!(["plans what would change"]));
    let apply = job("apply");
    assert_eq!(to_stack(&apply), (json!("deploys"), json!("guessed")));
    assert_eq!(
        (&apply["environment"], apply.get("plans")),
        (&json!("prod"), None)
    );
}

#[test]
fn the_map_shows_who_uses_what_across_repositories() {
    let world = World::new();
    let shop = "stack:shop/infra//envs/prod";
    let expected = [
        format!("repository:shop/infra stack {shop}"),
        format!("{shop} module module:platform/terraform-azurerm-database"),
        format!("{shop} module module:platform/tf-modules//network/hub"),
        format!("{shop} state stack:platform/network"),
        format!("{shop} state stack:platform/dns"),
        "repository:platform/tf-modules publishes module:platform/tf-modules//network/hub"
            .to_owned(),
    ];
    let inner = format!("{shop} module module:shop/infra//modules/web");
    let folder = edges(&world.map("shop/infra", Scope::Folder));
    let own = edges(&world.map("shop/infra", Scope::Repository));
    for edge in &expected {
        assert!(folder.contains(edge), "{edge} in {folder:#?}");
        assert!(own.contains(edge), "{edge} in {own:#?}");
    }
    assert!(own.contains(&inner) && !folder.contains(&inner));
    // Seen from the other side.
    let network = edges(&world.map("platform/network", Scope::Repository));
    assert!(
        network.contains(&expected[3]) && !network.contains(&expected[1]),
        "{network:#?}"
    );
    let map = world.map("shop/infra", Scope::Folder);
    let node = find(&map["nodes"], |one| {
        one["kind"] == "stack" && one["label"] == "envs/prod"
    });
    assert_eq!(
        (&node["resources"], &node["environments"]),
        (&json!(2), &json!(["prod"]))
    );
}

#[test]
fn versions_of_modules_and_providers_are_judged_and_changed() {
    let world = World::new();
    let snapshot = world.look("shop/infra");
    let uses = json!(versions(&snapshot).uses);
    let of = |kind: &str, written: &Value| {
        find(&uses, |one| {
            one["kind"] == kind && one["written"] == *written
        })
        .clone()
    };
    let database = of("module", &json!("1.0.0"));
    assert_eq!(
        (&database["state"], &database["newest"]),
        (&json!("outdated"), &json!("1.4.0"))
    );
    let hub = of("module", &json!("v1.0.0"));
    assert_eq!(
        (&hub["state"], &hub["newest"]),
        (&json!("outdated"), &json!("v2.0.0"))
    );
    let cache = of("module", &Value::Null);
    assert_eq!(
        (&cache["state"], &cache["pin"]),
        (&json!("moving"), &json!("latest"))
    );
    let provider = of("provider", &json!("~> 3.90"));
    assert_eq!(
        (&provider["state"], &provider["newest"], &provider["locked"]),
        (&json!("outdated"), &json!("4.12.0"), &json!("3.90.1"))
    );

    let private = private_rules(world.dir.path());
    let change = |usage: &Value, to: &str| {
        let snapshot = world.look("shop/infra");
        let wanted = NewVersion {
            usage: usage["id"].as_str().unwrap().to_owned(),
            to: To::Version(to.to_owned()),
        };
        let here = environment(&private, snapshot.own());
        let plan = change_version(&snapshot, &here, &wanted).unwrap();
        assert_eq!(plan.blocked, None);
        let steps = plan
            .steps
            .iter()
            .map(|one| format!("{}{:?}", one.text, one.detail));
        let shown = format!("{:?}{:?}", steps.collect::<Vec<_>>(), plan.warnings);
        (plan.run)().unwrap();
        shown
    };
    let shown = change(&provider, "4.12.0");
    assert!(
        shown.contains("init -upgrade") && shown.contains("major step"),
        "{shown}"
    );
    // The user can name what the registry calls 1.4.0 the way the tag has it.
    change(&database, "v1.4.0");
    let shown = change(&hub, "v2.0.0");
    assert!(!shown.contains("hidden-token"), "{shown}");
    change(&cache, "1.4.0");
    let after = fs::read_to_string(world.folder("shop/infra").join("envs/prod/main.tf")).unwrap();
    let expected = SHOP
        .replace("~> 3.90", "~> 4.12")
        .replace("\"1.0.0\"", "\"1.4.0\"")
        .replace("ref=v1.0.0", "ref=v2.0.0")
        .replace(
            "\"cache\" {\n  source = \"git.example.com/platform/database/azurerm\"\n",
            "\"cache\" {\n  source = \"git.example.com/platform/database/azurerm\"\n  version = \"1.4.0\"\n",
        );
    assert_eq!(after, expected);
}

#[test]
fn a_lock_file_that_does_not_fit_is_noticed() {
    let world = World::new();
    let file = world
        .folder("shop/infra")
        .join("envs/prod/.terraform.lock.hcl");
    let state = |world: &World| {
        let uses = json!(versions(&world.look("shop/infra")).uses);
        find(&uses, |one| one["kind"] == "provider")["state"].clone()
    };
    fs::write(&file, lock("4.0.0")).unwrap();
    assert_eq!(state(&world), "missing");
    fs::write(&file, "").unwrap();
    assert_eq!(state(&world), "missing");
    fs::remove_file(&file).unwrap();
    assert_eq!(state(&world), "moving");
    let answer = json!(terraform(&world.look("shop/infra")));
    find(&answer["findings"], |one| one["id"] == "no-lock-file");
}

#[test]
fn a_file_that_is_being_written_is_read_as_far_as_it_goes() {
    let world = World::new();
    let file = world.folder("shop/infra").join("envs/prod/main.tf");
    for end in (0..SHOP.len()).step_by(97) {
        fs::write(&file, &SHOP[..end]).unwrap();
        let snapshot = world.look("shop/infra");
        json!(terraform(&snapshot));
        json!(versions(&snapshot));
    }
    fs::write(
        &file,
        format!("{SHOP}resource \"azurerm_subnet\" \"new\" {{\n  name = \""),
    )
    .unwrap();
    let answer = json!(terraform(&world.look("shop/infra")));
    assert_eq!(answer["modules"][0]["incomplete"], true);
    assert_eq!(answer["modules"][0]["counts"]["resources"], 2);
}

#[test]
fn a_huge_repository_stays_within_bounds() {
    let world = World::new();
    let folder = world.folder("shop/infra");
    for n in 0..1_200 {
        let next = (n + 1) % 1_200;
        let text = format!("module \"next\" {{\n  source = \"../m{next}\"\n}}\nresource \"azurerm_subnet\" \"a\" {{\n  count = 2\n}}\n");
        let path = folder.join(format!("modules/m{n}"));
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("main.tf"), text).unwrap();
    }
    let started = std::time::Instant::now();
    let answer = json!(terraform(&world.look("shop/infra")));
    assert_eq!(answer["truncated"], true);
    let map = world.map("shop/infra", Scope::Repository);
    assert!(map["nodes"].as_array().unwrap().len() > 1_000);
    world.map("shop/infra", Scope::Folder);
    assert!(started.elapsed().as_secs() < 60);
}

fn ask(
    world: &World,
    project: &str,
    id: &str,
    version: Option<&str>,
) -> Result<ModuleAnswer, Error> {
    let snapshot = world.look(project);
    let here = environment(&private_rules(world.dir.path()), snapshot.own());
    let wanted = Wanted {
        module: id.to_owned(),
        version: version.map(str::to_owned),
        file: None,
    };
    module(&world.index, &snapshot, &here, &wanted)
}

const HUB: &str = "module:git.example.com/platform/tf-modules//network/hub";
const DATABASE: &str = "module:git.example.com/platform/terraform-azurerm-database";

#[test]
fn a_module_says_what_it_takes_to_call_it() {
    let world = World::new();
    let hub = r#"terraform {
  required_version = ">= 1.9"
  required_providers {
    azurerm = {
      source  = "hashicorp/azurerm"
      version = "~> 4.0"
    }
    random = {
      source = "hashicorp/random"
    }
  }
}
variable "name" {}
variable "admin_password" {
  default = "hidden-default"
}
variable "size" {
  default     = "small"
  description = "How large"
}
"#;
    let folder = world.folder("platform/tf-modules");
    fs::write(folder.join("network/hub/main.tf"), hub).unwrap();
    git(&folder, &["commit", "--quiet", "-am", "More"]);
    git(&folder, &["tag", "v2.1.0"]);
    // What is only on this machine is in no version.
    fs::write(
        folder.join("network/hub/more.tf"),
        "variable \"later\" {}\n",
    )
    .unwrap();
    let app = "terraform {\n  backend \"azurerm\" {}\n}\nmodule \"net\" {\n  source = \"git::https://git.example.com/platform/tf-modules.git//network/hub?ref=v2.0.0\"\n  name   = var.name\n  size   = \"hidden-size\"\n}\n";
    world.repo(
        "shop/app",
        &[("main.tf", app), (".terraform.lock.hcl", &lock("3.90.1"))],
        &[],
    );

    let ids: Vec<String> = world.map("shop/app", Scope::Folder)["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| one["id"].as_str().unwrap().to_owned())
        .collect();
    assert!(
        ids.contains(&HUB.to_owned()) && ids.contains(&DATABASE.to_owned()),
        "{ids:#?}"
    );

    let found = ask(&world, "shop/app", HUB, None).unwrap();
    assert_eq!(found.version.as_deref(), Some("v2.1.0"));
    assert!(found.installed.is_some() && !found.direct);
    let network = ask(&world, "platform/network", HUB, None).unwrap();
    let answer = json!(network);
    assert_eq!(answer["kind"], "terraform");
    assert_eq!(
        answer["source"],
        "git::https://git.example.com/platform/tf-modules.git//network/hub"
    );
    assert_eq!(answer["inputsComplete"], true);
    let names: Vec<_> = network
        .inputs
        .iter()
        .map(|one| (one.name.as_str(), one.required, one.sensitive))
        .collect();
    assert_eq!(
        names,
        [
            ("name", true, false),
            ("admin_password", false, true),
            ("size", false, false)
        ]
    );
    let user = find(&answer["users"], |one| one["project"] == "shop/app");
    assert_eq!(user["inputs"], json!({ "name": "var.name" }));
    let missing: Vec<_> = network.missing.iter().map(|one| one.id).collect();
    assert_eq!(
        missing,
        ["input", "terraform", "provider"],
        "{:#?}",
        network.missing
    );
    assert!(network.missing[2].text.contains("random"));
    assert!(!answer.to_string().contains("hidden"), "{answer:#}");

    // In another version it takes something else.
    let old = ask(&world, "platform/network", HUB, Some("v1.0.0")).unwrap();
    assert_eq!(old.inputs.len(), 1);
    assert!(ask(&world, "platform/network", HUB, Some("v9.0.0")).is_err());

    // From a registry it is called by another name, and its versions have no `v`.
    let database = json!(ask(&world, "shop/app", DATABASE, None).unwrap());
    assert_eq!(
        database["source"],
        "git.example.com/platform/database/azurerm"
    );
    assert_eq!(database["newest"], "1.4.0");
}

#[test]
fn only_a_module_of_somebody_else_can_be_called() {
    let world = World::new();
    for wrong in [
        "module:git.example.com/platform/network",
        "module:git.example.com/platform/tf-modules//network/none",
        "module:git.example.com/platform/tf-modules//../../etc",
        "module:other.example.org/platform/tf-modules//network/hub",
        "module:",
    ] {
        assert!(
            matches!(
                ask(&world, "shop/infra", wrong, None),
                Err(Error::Invalid(_))
            ),
            "{wrong}"
        );
    }
    let own = "module:git.example.com/shop/infra//modules/web";
    assert!(matches!(
        ask(&world, "shop/infra", own, None),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn a_provider_that_does_not_fit_is_said_before() {
    let world = World::new();
    let needs = "variable \"name\" {}\nterraform {\n  required_providers {\n    azurerm = {\n      source  = \"hashicorp/azurerm\"\n      version = \">= 4.0\"\n    }\n  }\n}\n";
    world.repo("platform/tf-queue", &[("main.tf", needs)], &["v1.0.0"]);
    let id = "module:git.example.com/platform/tf-queue";
    let found = ask(&world, "shop/infra", id, None).unwrap();
    let text = &found
        .missing
        .iter()
        .find(|one| one.id == "provider")
        .unwrap()
        .text;
    assert!(
        text.contains("3.90.1") && text.contains("envs/prod"),
        "{text}"
    );
}

#[test]
fn calling_a_module_is_a_task_that_runs_nothing() {
    let world = World::new();
    let snapshot = world.look("shop/infra");
    let hub = ask(&world, "shop/infra", HUB, None).unwrap();
    let task = install(
        &snapshot,
        &hub,
        &[("name".to_owned(), "hub".to_owned())].into(),
        Some("main"),
    )
    .unwrap();
    for words in [
        "`platform/tf-modules//network/hub`",
        "Do not run `terraform apply`",
        "`envs/prod`",
        "called here already",
        "plan of the pipeline",
        "git::https://git.example.com/platform/tf-modules.git//network/hub",
    ] {
        assert!(task.prompt.contains(words), "{words}: {}", task.prompt);
    }
    assert!(!task.prompt.contains("hidden"), "{}", task.prompt);
    let folder = world.folder("platform/tf-modules");
    fs::write(
        folder.join("network/hub/main.tf"),
        "variable \"door\" {\n  sensitive = true\n}\n",
    )
    .unwrap();
    git(&folder, &["commit", "--quiet", "-am", "Door"]);
    git(&folder, &["tag", "v3.0.0"]);
    let hub = ask(&world, "shop/infra", HUB, None).unwrap();
    let give = |value: &str| {
        install(
            &snapshot,
            &hub,
            &[("door".to_owned(), value.to_owned())].into(),
            None,
        )
    };
    assert!(give("open sesame").is_err());
    assert!(give("var.door").is_ok());
}

#[test]
fn stacks_are_compared_by_how_they_are_run() {
    let world = World::new();
    let template = r#"terraform {
  required_providers {
    azurerm = {
      source  = "hashicorp/azurerm"
      version = "~> 4.0"
    }
  }
  backend "azurerm" {}
}
module "hub" {
  source = "git::https://git.example.com/platform/tf-modules.git//network/hub?ref=v2.0.0"
}
module "queue" {
  source = "git::https://git.example.com/platform/tf-queue.git?ref=v1.0.0"
}
"#;
    world.repo(
        "platform/stack-template",
        &[
            ("main.tf", template),
            ("env/dev.tfvars", ""),
            ("env/prod.tfvars", ""),
        ],
        &[],
    );
    let local = SHOP.replace("backend \"azurerm\" {", "other {");
    fs::write(world.folder("shop/infra").join("envs/prod/main.tf"), &local).unwrap();
    let compare = |project: &str| -> Value {
        let snapshot = world.look(project);
        let private = private_templates(&world.dir.path().join("config"));
        let with = world.folder("platform/stack-template");
        let answer = template_of(&world.index, &snapshot, &private, Some(&with), None).unwrap();
        json!(distance(&world.index, &snapshot, &private, &answer, &Ways::default()).unwrap())
    };
    let found = compare("shop/infra");
    let of = |id: &str| find(&found["differences"], |one| one["id"] == id).clone();
    let hub = of("module:platform/tf-modules//network/hub|older");
    assert_eq!(
        (&hub["use"], &hub["fix"]["to"]),
        (&json!("high"), &json!("v2.0.0"))
    );
    assert_eq!(
        of("provider:hashicorp/azurerm|older")["here"]["text"],
        "~> 3.90"
    );
    assert_eq!(of("module:platform/tf-queue|missing")["use"], "low");
    assert_eq!(of("backend:kind|missing")["use"], "high");
    let layout = of("environments:layout|changed");
    let text = layout["text"].as_str().unwrap();
    assert!(
        text.contains("a folder for each") && text.contains("files of variables"),
        "{text}"
    );
    assert!(!found.to_string().contains("hidden"));

    fs::write(world.folder("shop/infra").join("envs/prod/main.tf"), SHOP).unwrap();
    find(&compare("shop/infra")["alike"], |one| {
        one["id"] == "backend:kind"
    });
    // Without Terraform there is nothing to compare.
    world.repo("shop/web", &[("README.md", "# Web\n")], &[]);
    let found = compare("shop/web").to_string();
    for word in ["module:", "provider:", "backend:", "environments:"] {
        assert!(!found.contains(word), "{word}: {found}");
    }
}
