//! Invented plans, as JSON and as the text of a job.
#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

use codevello_terraform::module::GroupKind;
use codevello_terraform::plan::{parse_json, parse_text, Action, Change, Plan, Report};
use serde_json::{json, Value};

const SECRET: &str = "s3cr3t-value";

fn resource(address: &str, actions: &[&str], before: &Value, after: &Value) -> Value {
    let name: Vec<&str> = address.rsplit('.').collect();
    json!({
        "address": address, "mode": "managed", "type": name[1], "name": name[0],
        "change": {
            "actions": actions, "before": before, "after": after,
            "after_unknown": {}, "before_sensitive": {}, "after_sensitive": {}
        }
    })
}

fn full(plan: &Value) -> Plan {
    match parse_json(plan.to_string().as_bytes()) {
        Some(Report::Full(plan)) => plan,
        other => panic!("{other:?}"),
    }
}

fn of(changes: &[Value]) -> Plan {
    full(
        &json!({ "format_version": "1.2", "planned_values": { "x": SECRET }, "resource_changes": changes }),
    )
}

fn change<'a>(plan: &'a Plan, address: &str) -> &'a Change {
    let mut changes = plan.changes.iter();
    changes.find(|one| one.address == address).unwrap()
}

fn names(change: &Change) -> Vec<(&str, bool, bool, bool)> {
    let attributes = change.attributes.iter();
    attributes
        .map(|one| {
            (
                one.name.as_str(),
                one.forces_replacement,
                one.sensitive,
                one.known,
            )
        })
        .collect()
}

#[test]
fn a_plan_says_what_changes_and_never_a_value() {
    let id = "/subscriptions/1/resourceGroups/rg-shop/providers/Microsoft.Web/sites/api";
    let mut app = resource(
        "module.web.azurerm_linux_web_app.api",
        &["update"],
        &json!({ "id": id, "password": SECRET, "same": 1, "tags": { "a": SECRET },
            "site_config": [{ "always_on": false, "x": 1 }], "app_settings": { "KEY": SECRET } }),
        &json!({ "id": id, "password": "other-s3cr3t-value", "same": 1, "tags": { "a": SECRET, "b": SECRET },
            "site_config": [{ "always_on": true, "x": 1 }], "app_settings": { "KEY": "n" } }),
    );
    app["module_address"] = json!("module.web");
    app["change"]["after_unknown"] = json!({ "url": true, "site_config": [{}] });
    app["change"]["after_sensitive"] = json!({ "password": true });
    let mut database = resource(
        "azurerm_mssql_database.orders",
        &["delete", "create"],
        &json!({ "collation": SECRET, "server_id": id }),
        &json!({ "collation": "B", "server_id": id }),
    );
    database["change"]["replace_paths"] = json!([["collation"]]);
    let mut vault = resource(
        "azurerm_key_vault.keys",
        &["delete"],
        &json!({ "resource_group_name": "rg-keys" }),
        &Value::Null,
    );
    vault["action_reason"] = json!("delete_because_no_resource_config");
    let mut moved = resource("azurerm_subnet.new", &["no-op"], &json!({}), &json!({}));
    moved["previous_address"] = json!("azurerm_subnet.old");
    let quiet = resource("azurerm_subnet.same", &["no-op"], &json!({}), &json!({}));
    let mut data = resource(
        "data.azurerm_client_config.me",
        &["read"],
        &json!({}),
        &json!({}),
    );
    data["mode"] = json!("data");

    let plan = of(&[app, moved, quiet, data, database, vault]);
    assert!(plan.is_complete);
    assert_eq!(plan.dangers, 2);
    let counts = plan.counts;
    assert_eq!(
        (counts.update, counts.replace, counts.delete, counts.none),
        (1, 1, 1, 2)
    );
    let order: Vec<_> = plan.changes.iter().map(|one| one.action).collect();
    assert_eq!(
        order,
        [
            Action::Delete,
            Action::Replace,
            Action::Update,
            Action::None
        ]
    );

    let app = change(&plan, "module.web.azurerm_linux_web_app.api");
    assert_eq!(
        names(app),
        [
            ("app_settings.KEY", false, false, true),
            ("password", false, true, true),
            ("site_config.always_on", false, false, true),
            ("tags.b", false, false, true),
            ("url", false, false, false),
        ]
    );
    assert_eq!(
        (app.group.kind, app.group.name.as_str()),
        (GroupKind::ResourceGroup, "rg-shop")
    );
    assert_eq!(app.module.as_deref(), Some("module.web"));
    let database = change(&plan, "azurerm_mssql_database.orders");
    assert_eq!(names(database), [("collation", true, false, true)]);
    assert!(database.danger.as_deref().unwrap().contains("made anew"));
    assert!(change(&plan, "azurerm_key_vault.keys").reason.is_some());
    assert_eq!(
        change(&plan, "azurerm_subnet.new").moved_from.as_deref(),
        Some("azurerm_subnet.old")
    );
    let everything = format!("{plan:?}{}", json!(plan.changes));
    assert!(!everything.contains(SECRET), "{everything}");
}

#[test]
fn json_that_is_no_plan_is_told_apart() {
    let counts = parse_json(br#"{"create":3,"update":1,"delete":0}"#);
    assert!(matches!(counts, Some(Report::Counts(one)) if (one.create, one.update) == (3, 1)));
    for text in [
        "",
        "[]",
        "{}",
        "{\"a\": 1}",
        "{\"create\": 1}",
        "{\"resource_changes\": 5}",
        "PK\u{3}",
    ] {
        assert!(parse_json(text.as_bytes()).is_none(), "{text}");
    }
    let odd = full(&json!({ "resource_changes": [{ "type": 3 }, null], "errored": true }));
    assert!(!odd.is_complete);
    let none = full(&json!({ "terraform_version": "1.9.0", "resource_changes": null }));
    assert!(none.is_complete && none.changes.is_empty());
    let deep = format!("{{\"resource_changes\": {}", "[".repeat(100_000));
    assert!(parse_json(deep.as_bytes()).is_none());
}

#[test]
fn a_huge_plan_keeps_what_is_dangerous() {
    let subnet = |n: usize| {
        let address = format!("azurerm_subnet.s{n}");
        resource(&address, &["create"], &Value::Null, &json!({}))
    };
    let mut changes: Vec<Value> = (0..5000).map(subnet).collect();
    changes.push(resource(
        "aws_s3_bucket.files",
        &["delete"],
        &json!({}),
        &Value::Null,
    ));
    let plan = of(&changes);
    assert_eq!((plan.counts.create, plan.changes.len()), (5000, 2000));
    assert_eq!(plan.changes[0].address, "aws_s3_bucket.files");
    assert!(!plan.is_complete);
}

const LOG: &str = r#"$ terraform plan -out=plan.cache
azurerm_resource_group.shop: Refreshing state... [id=/subscriptions/1/resourceGroups/rg-shop]

Note: Objects have changed outside of Terraform

  # azurerm_subnet.drift has changed
  ~ resource "azurerm_subnet" "drift" {
      ~ name = "a" -> "b"
    }

Terraform will perform the following actions:

  # azurerm_key_vault_secret.old will be destroyed
  # (because azurerm_key_vault_secret.old is not in configuration)
  - resource "azurerm_key_vault_secret" "old" {
      - name  = "old" -> null
      - value = (sensitive value) -> null
    }

  # azurerm_mssql_database.orders must be replaced
-/+ resource "azurerm_mssql_database" "orders" {
      ~ collation = "s3cr3t-value" -> "B" # forces replacement
      ~ id        = "/subscriptions/1/resourceGroups/rg-shop/providers/x" -> (known after apply)
        name      = "orders"
      ~ zones     = [ # forces replacement
          - "1",
          + "s3cr3t-value",
        ]
    }

  # module.web["a.b"].azurerm_linux_web_app.api will be updated in-place
  ~ resource "azurerm_linux_web_app" "api" {
        id                  = "/subscriptions/1/resourceGroups/rg-shop/providers/y"
      ~ app_settings        = {
          ~ "PASSWORD" = "s3cr3t-value" -> "n"
            # (3 unchanged elements hidden)
        }
      ~ password            = (sensitive value)
      ~ policy              = jsonencode(
          ~ {
              ~ inner = "s3cr3t-value"
            }
        )
        resource_group_name = "rg-web"
      ~ script              = <<-EOT
            always = s3cr3t-value
          - password = s3cr3t-value
            # module.fake.azurerm_key_vault.x will be destroyed
        EOT
      ~ tags                = {
          + "x" = "y"
        }
        # (11 unchanged attributes hidden)

      ~ site_config {
          ~ always_on = false -> true
          ~ cors {
              + allowed = "s3cr3t-value"
            }
            # (4 unchanged attributes hidden)
        }
    }

  # aws_instance.moved has moved to aws_instance.here
    resource "aws_instance" "here" {
        id = "i-1"
    }

  # data.aws_ami.x will be read during apply
 <= data "aws_ami" "x" {
      + id = (known after apply)
    }

Plan: 1 to add, 1 to change, 2 to destroy.

Changes to Outputs:
  + url      = "s3cr3t-value"
  ~ password = (sensitive value)

Saved the plan to: plan.cache
$ terraform -chdir=other plan
No changes. Your infrastructure matches the configuration.
"#;

#[test]
fn the_text_of_a_job_says_the_same() {
    let plans = parse_text(LOG.lines());
    assert_eq!(plans.len(), 2);
    let plan = &plans[0];
    assert!(plan.is_complete, "{plan:?}");
    let order: Vec<_> = plan
        .changes
        .iter()
        .map(|one| (one.address.as_str(), one.action))
        .collect();
    assert_eq!(
        order,
        [
            ("azurerm_key_vault_secret.old", Action::Delete),
            ("azurerm_mssql_database.orders", Action::Replace),
            (
                "module.web[\"a.b\"].azurerm_linux_web_app.api",
                Action::Update
            ),
            ("aws_instance.here", Action::None),
        ]
    );
    assert_eq!(plan.dangers, 2);
    let secret = &plan.changes[0];
    assert!(secret.reason.is_some() && secret.attributes.is_empty());
    let database = &plan.changes[1];
    assert_eq!(
        names(database),
        [
            ("collation", true, false, true),
            ("zones", true, false, true),
            ("id", false, false, false),
        ]
    );
    assert_eq!(database.group.name, "rg-shop");
    let app = &plan.changes[2];
    let shown: Vec<_> = app.attributes.iter().map(|one| one.name.as_str()).collect();
    let expected = [
        "app_settings",
        "password",
        "policy",
        "script",
        "site_config.always_on",
        "site_config.cors.allowed",
        "tags",
    ];
    assert_eq!(shown, expected);
    assert!(app.attributes[1].sensitive);
    assert_eq!(app.group.name, "rg-web");
    assert_eq!(app.module.as_deref(), Some("module.web[\"a.b\"]"));
    assert_eq!(
        plan.changes[3].moved_from.as_deref(),
        Some("aws_instance.moved")
    );
    assert_eq!(plan.outputs, ["url", "password"]);
    assert!(plans[1].is_complete && plans[1].changes.is_empty());
    assert!(!format!("{plans:?}").contains(SECRET));
}

#[test]
fn a_text_with_gaps_says_so() {
    // Something in a value that looks like a comment of Terraform is not believed.
    let plans = parse_text(LOG.lines());
    assert!(!format!("{plans:?}").contains("fake"));

    let start = LOG.find("  # module.web").unwrap();
    let late = parse_text(LOG[start..].lines());
    assert!(!late[0].is_complete);
    assert_eq!((late[0].counts.create, late[0].counts.delete), (1, 2));
    let early = parse_text(LOG[..start + 200].lines());
    assert!(!early[0].is_complete);
    assert_eq!(early[0].changes.len(), 3);
    assert!(parse_text("$ npm test\nok".lines()).is_empty());

    for (end, _) in LOG.char_indices() {
        assert!(!format!("{:?}", parse_text(LOG[..end].lines())).contains(SECRET));
    }
}
