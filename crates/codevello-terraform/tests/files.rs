//! Invented repositories, read from their files alone.
#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

use codevello_terraform::environment::{mentions, By};
use codevello_terraform::module::{At, File, GroupKind};
use codevello_terraform::source::Source;
use codevello_terraform::tree::{read, Role, Tree, Unit};

fn files(files: &[(&str, &str)]) -> Vec<File> {
    let file = |(path, text): &(&str, &str)| File {
        path: (*path).to_owned(),
        text: (*text).to_owned(),
    };
    files.iter().map(file).collect()
}

fn tree(all: &[(&str, &str)]) -> Tree {
    read(&files(all), &[])
}

fn unit<'a>(tree: &'a Tree, folder: &str) -> &'a Unit {
    let mut units = tree.units.iter();
    units.find(|one| one.module.folder == folder).unwrap()
}

const SHOP: &str = r#"
terraform {
  required_version = ">= 1.9"
  required_providers {
    azurerm = {
      source  = "hashicorp/azurerm"
      version = "~> 4.1"
    }
  }
  backend "azurerm" {
    key        = "shop.tfstate"
    access_key = "9f86d081884c7d659a2f"
  }
}
provider "azurerm" {
  features {}
}
variable "db_password" {
  type    = string
  default = "hunter2-hunter2"
}
variable "region" {
  type        = string
  description = "Where it runs"
  default     = "westeurope"
}
variable "sizes" {
  type      = map(string)
  sensitive = true
  default   = { a = "hunter3" }
}
locals {
  group = azurerm_resource_group.shop.name
}
resource "azurerm_resource_group" "shop" {
  name = "rg-shop"
}
resource "azurerm_mssql_server" "db" {
  resource_group_name = local.group
}
resource "azurerm_mssql_database" "orders" {
  server_id = azurerm_mssql_server.db.id
}
resource "azurerm_mssql_firewall_rule" "all" {
  count     = 2
  server_id = azurerm_mssql_server.db.id
}
resource "azurerm_subnet" "other" {
  resource_group_name = var.network_group
}
resource "azurerm_role_definition" "none" {}
resource "random_password" "db" {}
data "azurerm_client_config" "me" {}
module "network" {
  source = "../modules/network"
}
module "monitoring" {
  source = "git.example.com/platform/monitoring/azurerm"
}
data "terraform_remote_state" "hub" {
  backend = "azurerm"
  config = {
    key = "hub.tfstate"
  }
}
output "password" {
  value     = random_password.db.result
  sensitive = true
}
"#;

const LOCK: &str = r#"
provider "registry.terraform.io/hashicorp/azurerm" {
  version     = "4.12.0"
  constraints = "~> 4.1"
  hashes = [
    "h1:abc=",
  ]
}
"#;

#[test]
fn a_stack_is_read_with_everything_in_it() {
    let tree = tree(&[
        ("shop/main.tf", SHOP),
        ("shop/.terraform.lock.hcl", LOCK),
        ("modules/network/main.tf", "variable \"cidr\" {}\n"),
    ]);
    let shop = unit(&tree, "shop");
    assert_eq!((shop.role, shop.role_is_read), (Role::Stack, true));
    let network = unit(&tree, "modules/network");
    assert_eq!((network.role, network.role_is_read), (Role::Module, true));
    let module = &shop.module;
    assert!(!module.is_incomplete);
    assert_eq!(module.requires.as_deref(), Some(">= 1.9"));
    let providers: Vec<_> = module
        .providers
        .iter()
        .map(|one| (one.name.as_str(), one.locked.as_deref()))
        .collect();
    assert_eq!(providers, [("azurerm", Some("4.12.0")), ("random", None)]);
    let backend = module.backend.as_ref().unwrap();
    assert_eq!(backend.keeps.name(), Some("shop.tfstate"));
    assert_eq!(module.reads[0].keeps.name(), Some("hub.tfstate"));
    assert!(matches!(module.calls[0].from, Source::Local(_)));
    assert!(module.outputs[0].is_sensitive);
    assert_eq!(module.resources.iter().filter(|one| one.is_data).count(), 1);
}

#[test]
fn resources_are_grouped_as_far_as_the_files_say_it() {
    let tree = tree(&[("main.tf", SHOP)]);
    let resources = &unit(&tree, "").module.resources;
    let group = |address: &str| {
        let resource = resources.iter().find(|one| one.address == address).unwrap();
        let group = resource.group.as_ref();
        group.map(|one| (one.kind, one.name.as_str(), one.is_guess))
    };
    let shop = |is_guess| Some((GroupKind::ResourceGroup, "rg-shop", is_guess));
    assert_eq!(group("azurerm_resource_group.shop"), shop(false));
    assert_eq!(group("azurerm_mssql_server.db"), shop(false));
    assert_eq!(group("azurerm_mssql_database.orders"), shop(true));
    assert_eq!(group("azurerm_mssql_firewall_rule.all"), shop(true));
    let named = Some((GroupKind::ResourceGroup, "network_group", false));
    assert_eq!(group("azurerm_subnet.other"), named);
    assert_eq!(group("azurerm_role_definition.none"), None);
    let rule = resources.iter().find(|one| one.many).unwrap();
    assert_eq!(rule.uses, ["azurerm_mssql_server.db"]);
}

#[test]
fn secrets_stay_where_they_are() {
    let secrets = [
        "hunter2",
        "hunter3",
        "9f86d081884c7d659a2f",
        "in-the-values",
    ];
    let tree = tree(&[
        ("main.tf", SHOP),
        ("prod.tfvars", "password = \"in-the-values\"\n"),
        ("prod.tfbackend", "access_key = \"in-the-values\"\n"),
    ]);
    let everything = format!("{tree:?}");
    for secret in secrets {
        assert!(!everything.contains(secret), "{secret}");
    }
    let variables = &unit(&tree, "").module.variables;
    assert!(variables[0].is_sensitive && !variables[0].is_required);
    assert_eq!(variables[1].default.as_deref(), Some("\"westeurope\""));
}

#[test]
fn roles_follow_from_what_the_folders_do() {
    let module = "variable \"x\" {}\nresource \"azurerm_subnet\" \"a\" {}\n";
    let tree = tree(&[
        ("main.tf", module),
        ("modules/sub/main.tf", "variable \"y\" {}"),
        (
            "examples/full/main.tf",
            "module \"all\" {\n  source = \"../..\"\n}\nprovider \"azurerm\" {\n  features {}\n}",
        ),
        ("run/main.tf", "resource \"azurerm_subnet\" \"a\" {}\n"),
        ("run/half.tf", "module \"gone\" {\n  source = \"./gone\"\n"),
        ("live/terragrunt.hcl", "include {}"),
    ]);
    let roles: Vec<_> = tree
        .units
        .iter()
        .map(|one| (one.module.folder.as_str(), one.role, one.role_is_read))
        .collect();
    let expected = [
        ("", Role::Module, false),
        ("examples/full", Role::Example, true),
        ("modules/sub", Role::Module, false),
        ("run", Role::Stack, false),
    ];
    assert_eq!(roles, expected);
    assert!(unit(&tree, "run").module.is_incomplete);
    assert_eq!(tree.missing[0].folder, "run/gone");
    assert_eq!(&*tree.terragrunt[0].path, "live/terragrunt.hcl");
}

#[test]
fn environments_are_told_apart_in_every_usual_way() {
    let stack = "terraform {\n  backend \"azurerm\" {}\n}\n";
    let one = [
        ("infra/main.tf", stack),
        ("infra/env/dev.tfvars", ""),
        ("infra/env/prod.tfvars", ""),
        ("infra/env/berlin.tfvars", ""),
        ("infra/terraform.tfvars", ""),
        ("infra/prod.tfbackend", "key = \"prod.tfstate\"\n"),
    ];
    let at = At {
        path: ".gitlab-ci.yml".into(),
        line: 4,
    };
    let named: Vec<_> =
        mentions("terraform plan -var-file=env/prod.tfvars -var-file env/berlin.tfvars")
            .into_iter()
            .chain(mentions("TF_WORKSPACE: qa"))
            .map(|one| (one, at.clone()))
            .collect();
    let tree_of_one = read(&files(&one), &named);
    let infra = unit(&tree_of_one, "infra");
    let found: Vec<_> = infra
        .environments
        .iter()
        .map(|one| (one.name.as_str(), one.by, one.is_read))
        .collect();
    let expected = [
        ("dev", By::Variables, false),
        ("prod", By::Variables, true),
        ("berlin", By::Variables, true),
        ("qa", By::Workspace, true),
    ];
    assert_eq!(found, expected);
    assert!(infra
        .states
        .iter()
        .any(|state| state.name() == Some("prod.tfstate")));

    let workspace = "locals {\n  n = terraform.workspace == \"prod\" ? 2 : 1\n}\n";
    let folders = tree(&[
        ("envs/dev/main.tf", stack),
        ("envs/prod/main.tf", workspace),
    ]);
    let dev = &unit(&folders, "envs/dev").environments[0];
    assert_eq!(
        (dev.name.as_str(), dev.by, dev.is_read),
        ("dev", By::Folder, false)
    );
    assert!(unit(&folders, "envs/prod").module.uses_workspaces);
}

#[test]
fn a_module_that_names_no_version_says_where_one_would_go() {
    let text = "module \"a\" {\r\n  source = \"git.example.com/platform/net/azurerm\"\r\n}\r\nmodule \"b\" {\n  source = \"git::https://git.example.com/p/m.git?depth=1\"\n}\n";
    let tree = tree(&[("main.tf", text)]);
    let calls = &unit(&tree, "").module.calls;
    let filled: Vec<String> = calls
        .iter()
        .map(|call| {
            let (at, before) = call.new_version.clone().unwrap();
            let end = if before.contains('"') { "\"" } else { "" };
            format!("{}{before}1.2.0{end}{}", &text[..at], &text[at..])
        })
        .collect();
    assert!(filled[0].contains("azurerm\"\r\n  version = \"1.2.0\"\r\n}"));
    assert!(filled[1].contains("m.git?depth=1&ref=1.2.0\""));
}

#[test]
fn nothing_hostile_stops_the_reading() {
    let deep = "x {\n".repeat(50_000);
    let wild = "resource \"a_b\" \"c\" {\n  x_id = a_b.c.id\n}\n".repeat(3000);
    let circle = "locals {\n  a = local.b\n  b = local.a\n}\nresource \"azurerm_x\" \"y\" {\n  resource_group_name = local.a\n}\n";
    let tree = tree(&[
        ("deep/main.tf", &deep),
        ("wild/main.tf", &wild),
        ("circle/main.tf", circle),
        (
            "json/main.tf.json",
            "{\"resource\": [[[{\"a\": 3}]]], \"module\": null}",
        ),
        ("json/lock/.terraform.lock.hcl", "provider {"),
        ("self/main.tf", "module \"me\" {\n  source = \"./\"\n}\n"),
        (
            "out/main.tf",
            "module \"x\" {\n  source = \"../../../../etc\"\n}\n",
        ),
    ]);
    assert_eq!(tree.units.len(), 6);
    assert!(tree.missing.is_empty());
}

#[test]
fn a_secret_inside_something_harmless_stays_there_too() {
    let text = r#"
variable "database" {
  default = {
    user     = "app"
    password = "hidden-one"
  }
}
variable "settings" {
  type = object({
    name  = string
    token = optional(string, "hidden-two")
  })
}
variable "db_pass" {
  default = "hidden-three"
}
variable "headers" {
  default = ["Authorization: Bearer hidden-four"]
}
variable "url" {
  default = "https://app:hidden-five@db.example.com"
}
variable "compass" {
  default = "north"
}
terraform {
  backend "http" {
    address = "https://ci:hidden-six@state.example.com/shop"
  }
}
"#;
    let tree = tree(&[("main.tf", text)]);
    let module = &unit(&tree, "").module;
    let of = |name: &str| {
        module
            .variables
            .iter()
            .find(|one| one.name == name)
            .unwrap()
    };
    for name in ["database", "db_pass", "headers", "url"] {
        assert!(
            of(name).default.is_none() && of(name).hides_default,
            "{name}"
        );
    }
    let kind = of("settings").kind.as_deref().unwrap();
    assert!(
        !kind.contains("hidden") && kind.contains("name  = string"),
        "{kind}"
    );
    assert_eq!(of("compass").default.as_deref(), Some("\"north\""));
    let state = module.backend.as_ref().unwrap().keeps.name().unwrap();
    assert_eq!(state, "https://state.example.com/shop");
}

#[test]
fn a_folder_can_be_written_with_backslashes() {
    let tree = tree(&[
        (
            "envs/dev/main.tf",
            "module \"net\" {\n  source = \"..\\\\..\\\\modules\\\\net\"\n}\n",
        ),
        ("modules/net/main.tf", "variable \"x\" {}\n"),
    ]);
    assert!(tree.missing.is_empty());
    assert_eq!(unit(&tree, "envs/dev").module.calls.len(), 1);
    assert!(matches!(
        unit(&tree, "envs/dev").module.calls[0].from,
        codevello_terraform::source::Source::Local(_)
    ));
}
