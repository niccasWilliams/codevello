//! Compares the tolerant reader with a strict YAML parser on valid files.

use codevello_gitlab::yaml::{parse, FileId, Node, Style, Value};
use saphyr_parser::{Event, Parser, ScalarStyle};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
enum Plain {
    Null,
    Text(String),
    List(Vec<Plain>),
    Map(Vec<(String, Plain)>),
}

fn ours(node: &Node) -> Plain {
    if node.is_null() {
        return Plain::Null;
    }
    match &node.value {
        Value::Null => Plain::Null,
        Value::Scalar(scalar) => {
            assert!(scalar.style != Style::Plain || !scalar.text.is_empty());
            Plain::Text(scalar.text.clone())
        }
        Value::Seq(items) => Plain::List(items.iter().map(|item| ours(item)).collect()),
        Value::Map(map) => Plain::Map(
            map.iter()
                .map(|entry| (entry.key.clone(), ours(&entry.value)))
                .collect(),
        ),
    }
}

struct Strict<'a> {
    events: std::vec::IntoIter<Event<'a>>,
    anchors: HashMap<usize, Plain>,
}

impl<'a> Strict<'a> {
    fn next(&mut self) -> Event<'a> {
        self.events.next().expect("a complete file")
    }

    fn node(&mut self, event: Event) -> Plain {
        let (id, node) = match event {
            Event::Alias(id) => return self.anchors[&id].clone(),
            Event::Scalar(text, style, id, _) => {
                let null = style == ScalarStyle::Plain && ["", "~", "null"].contains(&&*text);
                let text = text.into_owned();
                (id, if null { Plain::Null } else { Plain::Text(text) })
            }
            Event::SequenceStart(id, ..) => {
                let mut items = Vec::new();
                loop {
                    match self.next() {
                        Event::SequenceEnd => break,
                        event => items.push(self.node(event)),
                    }
                }
                (id, Plain::List(items))
            }
            Event::MappingStart(id, ..) => (id, self.map()),
            other => panic!("{other:?}"),
        };
        self.anchors.insert(id, node.clone());
        node
    }

    fn map(&mut self) -> Plain {
        let (mut entries, mut merges) = (Vec::new(), Vec::new());
        loop {
            let key = match self.next() {
                Event::MappingEnd => break,
                event => self.node(event),
            };
            let Plain::Text(key) = key else {
                panic!("{key:?}")
            };
            let event = self.next();
            let value = self.node(event);
            match (key.as_str(), value) {
                ("<<", Plain::List(sources)) => merges.extend(sources),
                ("<<", source) => merges.push(source),
                (_, value) => entries.push((key, value)),
            }
        }
        for merge in merges {
            let Plain::Map(more) = merge else {
                panic!("{merge:?}")
            };
            for (key, value) in more {
                if !entries.iter().any(|(known, _)| *known == key) {
                    entries.push((key, value));
                }
            }
        }
        Plain::Map(entries)
    }
}

fn strict(text: &str) -> Vec<Plain> {
    let events: Vec<_> = Parser::new_from_str(text)
        .map(|event| event.unwrap_or_else(|error| panic!("{error}\n{text}")).0)
        .collect();
    let mut reader = Strict {
        events: events.into_iter(),
        anchors: HashMap::new(),
    };
    let mut documents = Vec::new();
    while let Some(event) = reader.events.next() {
        match event {
            Event::StreamStart
            | Event::StreamEnd
            | Event::DocumentStart(..)
            | Event::DocumentEnd
            | Event::Nothing => {}
            event => documents.push(reader.node(event)),
        }
    }
    documents
}

#[test]
fn valid_files_are_read_as_a_strict_parser_reads_them() {
    let samples = include_str!("samples.yml.txt").split("=====\n");
    let mut count = 0;
    for text in samples {
        for text in [text.to_owned(), text.replace('\n', "\r\n")] {
            let parsed = parse(&text, FileId(0));
            assert_eq!(parsed.issues, [], "{text}");
            let documents: Vec<_> = parsed.documents.iter().map(|node| ours(node)).collect();
            assert_eq!(documents, strict(&text), "{text}");
            count += 1;
        }
    }
    assert!(count > 20);
}
