//! The Terraform of a small made-up company: a platform team with modules and a network, and a
//! shop that uses both.
#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

use codevello_repo::{
    change_version, environment, map, private_rules, terraform, versions, Index, Look, NewVersion,
    Scope, Snapshot, To,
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
        let pipeline = "plan:\n  script:\n    - cd envs/prod\n    - terraform plan\n";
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
        json!(map(&self.look(project), &private, scope, None))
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
