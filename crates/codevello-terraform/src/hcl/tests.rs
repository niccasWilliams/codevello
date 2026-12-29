use super::*;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

const WHOLE: &str = r#"
# A comment with "quotes" and { braces
terraform {
  required_version = ">= 1.9"
  required_providers {
    azurerm = { source = "hashicorp/azurerm", version = "~> 4.1" }
    aws = {
      source  = "hashicorp/aws"
      version = "5.0" // here
    }
  }
}
/* resource "gone" "x" {
} */
resource "azurerm_linux_web_app" "api" {
  for_each = { for k, v in var.apps : k => v if v.on }
  name     = "${var.prefix}-${each.key}-${join("-", ["a", "}"])}"
  tags     = merge(local.tags, { "Cost Center" = 12, plain : "x" })
  script   = <<-EOT
    #!/bin/sh
    resource "not" "real" {
    echo "$${HOME} ${azurerm_subnet.main["x"].id}"
  EOT
  site_config { always_on = true }
  zones = [
    "1", # first
    "2",
  ]
  escaped = "a \"b\" \\ \u00e4 $${x} 100%"
  dynamic "identity" {
    for_each = [1]
    content {
      type = "SystemAssigned"
    }
  }
}
output "last" {
  value = var.a ? azurerm_linux_web_app.api["b"].id : null
}
"#;

fn shape(body: &Body, depth: usize, into: &mut String) {
    for attribute in &body.attributes {
        let text = attribute.value.text().unwrap_or("-");
        let _ = writeln!(into, "{depth} {} = {text}", attribute.name);
    }
    for block in &body.blocks {
        let _ = writeln!(into, "{depth} {} {:?}", block.kind, block.labels);
        shape(&block.body, depth + 1, into);
    }
}

fn strict_shape(body: &hcl_edit::structure::Body, depth: usize, into: &mut String) {
    for attribute in body.attributes() {
        let text = attribute.value.as_str().unwrap_or("-");
        let _ = writeln!(into, "{depth} {} = {text}", attribute.key.as_str());
    }
    for block in body.blocks() {
        let labels: Vec<&str> = block
            .labels
            .iter()
            .map(hcl_edit::structure::BlockLabel::as_str)
            .collect();
        let _ = writeln!(into, "{depth} {} {labels:?}", block.ident.as_str());
        strict_shape(&block.body, depth + 1, into);
    }
}

#[test]
fn a_whole_file_is_read_like_a_strict_parser_reads_it() {
    for text in [WHOLE.to_owned(), WHOLE.replace('\n', "\r\n")] {
        let document = parse(&text);
        assert!(!document.is_damaged);
        let (mut own, mut strict) = (String::new(), String::new());
        shape(&document.body, 0, &mut own);
        strict_shape(&text.parse().unwrap(), 0, &mut strict);
        assert_eq!(own, strict);
    }
}

#[test]
fn references_are_found_wherever_they_hide() {
    let document = parse(WHOLE);
    let api = document.body.blocks("resource").next().unwrap();
    let named: Vec<String> = api
        .body
        .references()
        .iter()
        .map(|one| one.parts().join("."))
        .collect();
    for wanted in [
        "var.apps",
        "var.prefix",
        "each.key",
        "local.tags",
        "azurerm_subnet.main.id",
    ] {
        assert!(named.contains(&wanted.to_owned()), "{wanted} in {named:?}");
    }
    assert!(!named.iter().any(|one| one.contains("HOME")));
    let output = document.body.blocks("output").next().unwrap();
    let last = output.body.get("value").unwrap().references();
    assert_eq!(last[1].parts(), ["azurerm_linux_web_app", "api", "id"]);
}

#[test]
fn what_is_being_typed_costs_only_itself() {
    let after = "\nresource \"b\" \"after\" {\n  x = \"1\"\n}\n";
    for half in [
        "resource \"a\" \"b\" {",
        "resource \"a\" \"b\" {\n  name = ",
        "resource \"a\" \"b\" {\n  name = \"",
        "resource \"a\" \"b\" {\n  name = \"${var.x\n}",
        "resource \"a\" \"b\" {\n  name = [1, {\n}",
        "resource \"a\" \"b\" {\n  name = foo(\n",
        "resource \"a\" \"b\" {\n  name = <<EOT\nxx\n}",
        "resource \"a\"",
        "resource \"a\" \"b\" {\n  /* no end\n}",
        "resource \"a\" \"b\" {\n  = 3\n  block {\n}",
        "}\n]\n)",
    ] {
        let text = format!("{half}{after}");
        let document = parse(&text);
        assert!(document.is_damaged, "{half:?}");
        let last = document.body.blocks("resource").last().unwrap();
        assert_eq!(last.labels, ["b", "after"], "{half:?}");
        assert_eq!(last.body.text("x"), Some("1"));
    }
}

#[test]
fn every_beginning_of_a_file_can_be_read() {
    let json = r#"{"resource": {"a": {"b": [{"x": "${var.y[\"k\"]}"}]}}, "data": 3}"#;
    for (text, json) in [(WHOLE, false), (json, true)] {
        for (end, _) in text.char_indices() {
            let part = &text[..end];
            let document = if json { parse_json(part) } else { parse(part) };
            document.body.references();
        }
    }
}

#[test]
fn a_hostile_file_is_read_in_no_time_and_brings_nothing_down() {
    let many = 100_000;
    let started = Instant::now();
    let marks = (0..many).fold(String::new(), |mut text, n| {
        let _ = writeln!(text, "x = <<A{n}");
        text
    });
    for text in [
        "a {".repeat(many),
        format!("x = {}", "[".repeat(many)),
        format!("x = {}{}", "[".repeat(many), "]".repeat(many)),
        format!("x = {}", "{a={".repeat(many)),
        "\"${".repeat(many),
        format!("x = {}", "\"${".repeat(many)),
        format!("x = \"{}", "$".repeat(many)),
        "<<A\n".repeat(many),
        marks,
        format!("x = {}", "a.b[".repeat(many)),
        format!("x = {}", "a.".repeat(many)),
        "}".repeat(many),
        "\u{0}\u{1f600}\\".repeat(many),
        "/*".repeat(many),
        "resource \"${\n".repeat(many),
    ] {
        parse(&text);
        parse_json(&text);
    }
    assert!(started.elapsed() < Duration::from_secs(60));
}

#[test]
fn json_becomes_the_same_blocks() {
    let text = r#"{
  "terraform": { "backend": { "azurerm": { "key": "shop.tfstate" } },
    "required_providers": { "azurerm": { "source": "hashicorp/azurerm", "version": "~> 4.1" } } },
  "module": { "network": { "source": "./net" } },
  "resource": { "azurerm_subnet": { "main": [{ "name": "${var.name}", "delegation": [{ "name": "x" }] }] } }
}"#;
    let document = parse_json(text);
    assert!(!document.is_damaged);
    let terraform = document.body.blocks("terraform").next().unwrap();
    let backend = terraform.body.blocks("backend").next().unwrap();
    assert_eq!(
        (&*backend.labels[0], backend.body.text("key")),
        ("azurerm", Some("shop.tfstate"))
    );
    let subnet = document.body.blocks("resource").next().unwrap();
    assert_eq!(subnet.labels, ["azurerm_subnet", "main"]);
    assert_eq!(subnet.body.blocks("delegation").count(), 1);
    let name = subnet.body.get("name").unwrap();
    assert_eq!(name.references()[0].parts(), ["var", "name"]);
    assert!(parse_json("{\"resource\": {").is_damaged);
    assert!(parse_json("[1]").is_damaged);
}
