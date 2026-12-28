use super::fixtures::{all, Case};
use super::*;

fn facts(case: &Case) -> Facts {
    Facts {
        state: RunState::Failed,
        failure: Some(case.failure.to_owned()),
        tags: vec!["gpu".to_owned()],
    }
}

fn shown(log: &JobLog) -> Vec<&str> {
    let lines = log.sections.iter().flat_map(|section| &section.lines);
    lines.map(String::as_str).collect()
}

#[test]
fn what_decides_is_always_kept_and_little_else() {
    let redactor = SecretRedactor::new();
    let cases = all();
    assert!(cases.len() >= 25);
    assert!(
        cases
            .iter()
            .filter(|case| case.log.lines().count() > 2_000)
            .count()
            >= 5
    );
    let (mut lines, mut left, mut bytes, mut bytes_left) = (0, 0, 0, 0);
    for case in &cases {
        let reduced = reduce(1, case.log.as_bytes(), &facts(case), &redactor);
        let shown = shown(&reduced);
        for text in case.decisive {
            let kept = shown.iter().any(|line| line.contains(text));
            assert!(
                kept,
                "{}: lost {text:?} in\n{}",
                case.name,
                shown.join("\n")
            );
        }
        assert!(shown.len() <= 150, "{}: {} lines", case.name, shown.len());
        assert!(
            shown.iter().all(|line| !line.contains('\x1b')),
            "{}",
            case.name
        );
        let diagnosis = reduced
            .diagnosis
            .as_ref()
            .map_or("", |found| found.text.as_str());
        let fits = if case.says.is_empty() {
            diagnosis.is_empty()
        } else {
            diagnosis.contains(case.says)
        };
        assert!(fits, "{}: {diagnosis}", case.name);

        let size: usize = shown.iter().map(|line| line.len() + 1).sum();
        println!(
            "{:28} {:5} lines {:7} bytes -> {:3} lines {:5} bytes",
            case.name,
            reduced.total_lines,
            case.log.len(),
            shown.len(),
            size
        );
        if std::env::var_os("SHOW_LOGS").is_some() {
            for section in &reduced.sections {
                println!(
                    "    [{:?}] {} from {}",
                    section.reason, section.title, section.first_line
                );
                println!("      {}", section.lines.join("\n      "));
            }
        }
        lines += reduced.total_lines;
        left += shown.len();
        bytes += case.log.len();
        bytes_left += size;
    }
    println!("all: {lines} -> {left} lines, {bytes} -> {bytes_left} bytes");
    assert!(left * 20 < lines, "{left} of {lines} lines are left");
}

#[test]
fn the_diagnosed_line_is_kept_among_thousands_of_other_errors() {
    let mut names = ["alpha", "beta", "gamma", "delta"].iter().cycle();
    for place in [0, 1, 700, 1_500, 2_998, 2_999] {
        let mut lines = vec!["$ ./check.sh".to_owned()];
        lines.extend((0..3_000).map(|number| {
            let name = names.next().unwrap().repeat(number % 9 + 1);
            format!("error: item {name} failed")
        }));
        lines[place + 1] = "curl: (6) Could not resolve host: packages.example.com".into();
        lines.push("ERROR: Job failed: exit code 1".into());
        let log = lines.join("\n");
        let facts = Facts {
            state: RunState::Failed,
            failure: None,
            tags: Vec::new(),
        };
        let reduced = reduce(1, log.as_bytes(), &facts, &SecretRedactor::new());
        let diagnosis = reduced.diagnosis.as_ref().unwrap();
        assert!(diagnosis.text.contains("packages.example.com"));
        assert_eq!(diagnosis.line, place + 2);
        let shown = shown(&reduced);
        assert!(
            shown.iter().any(|line| line.starts_with("curl: (6)")),
            "{place}"
        );
        assert!(shown.len() <= 150);
    }
}

#[test]
fn every_line_keeps_the_number_it_has_in_the_log() {
    let redactor = SecretRedactor::new();
    for case in all() {
        let facts = facts(&case);
        let mut reader = Reader::new(redactor.clone());
        reader.feed(case.log.as_bytes());
        let reduced = reduced(1, &reader, &facts, &redactor);
        for section in &reduced.sections {
            let whole = asked(
                1,
                &reader,
                &facts,
                &redactor,
                section.first_line,
                section.lines.len(),
            );
            assert_eq!(
                whole.unwrap().sections[0].lines,
                section.lines,
                "{}",
                case.name
            );
        }
        let mut before = 0;
        for section in &reduced.sections {
            assert!(section.first_line > before, "{}", case.name);
            before = section.first_line + section.lines.len() - 1;
        }
    }
}

#[test]
fn a_job_that_did_not_fail_has_an_end_and_no_diagnosis() {
    let case = &all()[0];
    for state in [RunState::Success, RunState::Running] {
        let facts = Facts {
            state,
            failure: None,
            tags: Vec::new(),
        };
        let reduced = reduce(1, case.log.as_bytes(), &facts, &SecretRedactor::new());
        assert_eq!(reduced.diagnosis, None);
        assert_eq!(reduced.complete, state == RunState::Success);
        assert!(reduced
            .sections
            .iter()
            .all(|section| section.reason == Reason::End));
    }
}

#[test]
fn credentials_in_a_log_are_hidden_in_every_answer() {
    let token = ["glp", "at-abcDEF1234567890"].concat();
    let log = format!(
        "$ curl --header \"PRIVATE-TOKEN: {token}\" https://git.example.com\n\
         error: 403 for https://bot:{token}@git.example.com\nERROR: Job failed: exit code 22\n"
    );
    let redactor = SecretRedactor::new();
    let facts = Facts {
        state: RunState::Failed,
        failure: None,
        tags: Vec::new(),
    };
    let reduced = reduce(1, log.as_bytes(), &facts, &redactor);
    assert!(reduced.diagnosis.is_some());
    assert!(!format!("{reduced:?}").contains("abcDEF"), "{reduced:?}");
    let mut reader = Reader::new(redactor.clone());
    reader.feed(log.as_bytes());
    let asked = asked(1, &reader, &facts, &redactor, 1, 10).unwrap();
    assert_eq!(asked.sections[0].lines.len(), 3);
    assert!(!format!("{asked:?}").contains("abcDEF"), "{asked:?}");
}

#[test]
fn hostile_input_is_survived() {
    let facts = Facts {
        state: RunState::Failed,
        failure: None,
        tags: Vec::new(),
    };
    let redactor = SecretRedactor::new();
    let long = "error ".repeat(100_000);
    for log in [
        &b"\n\n\n"[..],
        b"\r\r\r",
        b"\x1b[",
        b"\xff\xfe\n\xff error",
        long.as_bytes(),
        b"$ ",
    ] {
        reduce(1, log, &facts, &redactor);
    }
}
