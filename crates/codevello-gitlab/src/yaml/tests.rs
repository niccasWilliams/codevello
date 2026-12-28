use super::*;
use std::fmt::Write;

fn read(text: &str) -> Parsed {
    parse(text, FileId(0))
}

/// The node written compactly, so that a test shows structure and not spans.
fn show(node: &Node) -> String {
    let tag = node
        .tag
        .as_deref()
        .map_or(String::new(), |tag| format!("{tag} "));
    let value = match &node.value {
        Value::Null => "~".to_owned(),
        Value::Scalar(scalar) => format!("{:?}", scalar.text),
        Value::Seq(items) => {
            let items: Vec<_> = items.iter().map(|item| show(item)).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Map(map) => {
            let entries = map.iter();
            let entries: Vec<_> = entries
                .map(|entry| format!("{}: {}", entry.key, show(&entry.value)))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
    };
    format!("{tag}{value}")
}

fn first(text: &str) -> String {
    show(&read(text).documents[0])
}

#[test]
fn a_line_being_typed_costs_only_itself() {
    // (file, what is understood)
    let cases = [
        (
            "build:\n  sta\n  script: make\n",
            "{build: {script: \"make\"}}",
        ),
        (
            "build:\n  script: make\n  sta",
            "{build: {script: \"make\"}}",
        ),
        (
            "build:\n  extends:\n  script: make\n",
            "{build: {extends: ~, script: \"make\"}}",
        ),
        (
            "build:\n  extends: \n\ntest:\n  script: x\n",
            "{build: {extends: ~}, test: {script: \"x\"}}",
        ),
        ("sta\nbuild:\n  script: x\n", "{build: {script: \"x\"}}"),
        (
            "build:\n  needs: [a, \n  script: x\n",
            "{build: {needs: [\"a\"], script: \"x\"}}",
        ),
        (
            "build:\n  needs: [\"a\n  script: x\n",
            "{build: {needs: [\"a\"], script: \"x\"}}",
        ),
        (
            "build:\n  image: \"ruby\n  script: x\n",
            "{build: {image: \"ruby\", script: \"x\"}}",
        ),
        (
            "a:\n  - !reference [.x, \nb: 1\n",
            "{a: [!reference [\".x\"]], b: \"1\"}",
        ),
        ("a:\n  - \n  - x\n", "{a: [~, \"x\"]}"),
        (
            "a:\n  script: x\n    odd: y\nb: 1\n",
            "{a: {script: \"x\"}, b: \"1\"}",
        ),
        (
            "variables: {A: 1, \nb: 2\n",
            "{variables: {A: \"1\"}, b: \"2\"}",
        ),
        ("a: *gone\nb: 2\n", "{a: ~, b: \"2\"}"),
    ];
    for (text, expected) in cases {
        assert_eq!(first(text), expected, "{text}");
    }
}

#[test]
fn a_header_and_the_configuration_are_two_documents() {
    let parsed =
        read("# About\nspec:\n  inputs:\n    stage:\n---\nbuild:\n  stage: $[[ inputs.stage ]]\n");
    let documents: Vec<_> = parsed.documents.iter().map(|node| show(node)).collect();
    assert_eq!(
        documents,
        [
            "{spec: {inputs: {stage: ~}}}",
            "{build: {stage: \"$[[ inputs.stage ]]\"}}"
        ]
    );
    assert_eq!(
        read("---\na: 1\n").documents.len(),
        1,
        "a marker at the top opens the first"
    );
}

#[test]
fn windows_line_ends_change_no_value_and_no_place() {
    let unix = "a:\n  script:\n    - |\n      one\n      two\n    - \"x\n      y\"\nb: 'z'\n";
    let windows = unix.replace('\n', "\r\n");
    assert_eq!(first(unix), first(&windows));
    let parsed = read(&windows);
    let entry = &parsed.documents[0].map().unwrap().0[1];
    assert_eq!(&windows[entry.key_span.start..entry.key_span.end], "b");
    assert_eq!(
        &windows[entry.value.span.start..entry.value.span.end],
        "'z'"
    );
}

#[test]
fn places_name_what_was_written() {
    let text = "job: # note\n  extends: [.a, '.b']  # more\n  image: \"ü\"\n";
    let parsed = read(text);
    let job = parsed.documents[0].get("job").unwrap();
    let written: Vec<_> = (job.get("extends").unwrap().items().iter())
        .map(|item| &text[item.span.start..item.span.end])
        .collect();
    assert_eq!(written, [".a", "'.b'"]);
    let image = job.map().unwrap().entry("image").unwrap();
    assert_eq!(&text[image.key_span.start..image.key_span.end], "image");
    assert_eq!(&text[image.value.span.start..image.value.span.end], "\"ü\"");
}

#[test]
fn a_repeated_key_is_reported_and_the_last_one_counts() {
    let parsed = read("job:\n  script: one\njob:\n  script: two\n");
    assert_eq!(show(&parsed.documents[0]), "{job: {script: \"two\"}}");
    assert!(matches!(&parsed.issues[0].kind, IssueKind::Duplicate { key, .. } if key == "job"));
}

#[test]
fn hostile_files_stay_small_and_quick() {
    let mut bomb = String::from("a0: &a0 [x, x, x, x, x, x, x, x, x]\n");
    for level in 1..40 {
        let before = format!("*a{}, ", level - 1).repeat(9);
        writeln!(bomb, "a{level}: &a{level} [{before}]").unwrap();
    }
    let deep_flow = "[".repeat(200_000);
    let deep_block: String = (0..2_000).map(|depth| " ".repeat(depth) + "a:\n").collect();
    let quotes = "a:\n".to_owned() + &"  - \"x\n".repeat(50_000);
    let one_quote = "a: \"\n".to_owned() + &"  x\n".repeat(200_000);
    let merges = "a: &a {b: 1}\n".to_owned() + &"c:\n  <<: [*a, *a, *a, *a]\n".repeat(20_000);
    let start = std::time::Instant::now();
    for text in [bomb, deep_flow, deep_block, quotes, one_quote, merges] {
        assert_eq!(read(&text).documents.len(), 1);
    }
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

/// Every place in a tree lies in its text.
fn check(node: &Node, text: &str) {
    assert!(
        text.get(node.span.start..node.span.end).is_some(),
        "{node:?}"
    );
    match &node.value {
        Value::Seq(items) => items.iter().for_each(|item| check(item, text)),
        Value::Map(map) => map.iter().for_each(|entry| check(&entry.value, text)),
        _ => {}
    }
}

/// Whatever is typed: the reader ends, and every place it names lies in the text.
#[test]
fn every_beginning_of_a_file_can_be_read() {
    let text = "spec:\n  inputs: {a: {default: \"x\"}}\n---\n.base: &base\n  script:\n    - |\n      ü=1\n    - !reference [.b, script]\n    - 'it''s'\r\n\"j ob\":\n  <<: *base\n  needs: [\"a\", {job: b, optional: true}]\n  x: >-\n    a\n     b\n\n    c\n";
    for (end, _) in text.char_indices() {
        for tail in ["", "\n", "\nz: 1\n", "\"", "[", ": "] {
            let text = text[..end].to_owned() + tail;
            for document in read(&text).documents {
                check(&document, &text);
            }
        }
    }
}
