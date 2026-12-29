//! Data that is thrown away in a database, which nothing brings back.

use super::line::{Feed, Known, Word};
use super::options::{base_name, operands, read, texts, Shape};
use super::{stop, Outcome, State};

type Names = &'static [&'static str];
type Client = (Names, Names, Names, Shape);

/// Clients of databases: the options that hold statements, those that name a file with them,
/// and all that take a value.
#[rustfmt::skip]
const CLIENTS: &[Client] = &[
    (&["psql", "pgcli"], &["-c", "--command"], &["-f", "--file"], Shape {
        letters: "cdfFhLopPRTUv",
        longs: &["--command", "--dbname", "--file", "--host", "--output", "--port", "--username", "--set",
            "--variable", "--log-file", "--pset", "--field-separator"],
    }),
    (&["mysql", "mariadb"], &["-e", "--execute"], &[], Shape {
        letters: "eDhPuS",
        longs: &["--execute", "--host", "--port", "--user", "--database", "--socket", "--defaults-file"],
    }),
    (&["sqlite3", "duckdb"], &["-c", "--cmd", "-cmd"], &["-init"], Shape {
        letters: "c",
        longs: &["--cmd"],
    }),
    (&["mongosh", "mongo"], &["--eval"], &["-f", "--file"], Shape {
        letters: "fupd",
        longs: &["--eval", "--file", "--host", "--port", "--username", "--password"],
    }),
    (&["sqlcmd"], &["-Q", "-q"], &["-i"], Shape { letters: "QqiSdUPo", longs: &[] }),
    (&["clickhouse-client"], &["-q", "--query"], &["--queries-file"], Shape {
        letters: "qhudm",
        longs: &["--query", "--queries-file", "--host", "--port", "--user", "--password", "--database"],
    }),
    (&["cqlsh", "usql", "snowsql", "cockroach", "influx", "bq"], &["-e", "-c", "-q", "--execute", "--command"],
        &["-f", "--file"], Shape {
        letters: "ecqfupdh",
        longs: &["--execute", "--command", "--file", "--host", "--url"],
    }),
    (&["redis-cli", "valkey-cli", "keydb-cli"], &[], &[], Shape {
        letters: "hpanuirs",
        longs: &["--user", "--pass", "--pattern", "--eval"],
    }),
];
/// Commands of tools for databases that begin anew. None of these words means anything else.
#[rustfmt::skip]
const RESETS: &[&str] = &[
    "db:drop", "db:drop:all", "db:purge", "db:reset", "db:schema:load", "db:migrate:reset", "db:seed:replant",
    "db:truncate_all", "db:wipe", "db:migrate:undo:all", "migrate:fresh", "migrate:refresh", "migrate:reset",
    "schema:drop", "doctrine:database:drop", "doctrine:schema:drop", "doctrine:mongodb:schema:drop",
    "ecto.drop", "ecto.reset", "--force-reset", "--accept-data-loss", "drop-all", "dropAll", "reset_db",
    "flywayClean",
];
/// The same as words behind the name of the tool, which may stand apart from each other.
#[rustfmt::skip]
const COMMANDS: &[(&str, &[&str])] = &[
    ("alembic", &["downgrade", "base"]),
    ("artisan", &["db", "wipe"]),
    ("database", &["drop"]),
    ("dbmate", &["drop"]),
    ("diesel", &["database", "reset"]),
    ("diesel", &["database", "drop"]),
    ("dotnet", &["ef", "database", "drop"]),
    ("dotnet-ef", &["database", "drop"]),
    ("dropdb", &[]),
    ("drizzle-kit", &["push", "--force"]),
    ("flyway", &["clean"]),
    ("goose", &["reset"]),
    ("goose", &["down-to", "0"]),
    ("knex", &["migrate:rollback", "--all"]),
    ("manage.py", &["flush"]),
    ("manage.py", &["migrate", "zero"]),
    ("django-admin", &["flush"]),
    ("migrate", &["drop"]),
    ("migrate", &["down", "-all"]),
    ("mongorestore", &["--drop"]),
    ("mysqladmin", &["drop"]),
    ("mariadb-admin", &["drop"]),
    ("pg_restore", &["--clean"]),
    ("pg_restore", &["-c"]),
    ("prisma", &["migrate", "reset"]),
    ("sqitch", &["revert"]),
    ("sqlx", &["database", "drop"]),
    ("sqlx", &["database", "reset"]),
    ("supabase", &["db", "reset"]),
    ("wp", &["db", "reset"]),
    ("wp", &["db", "drop"]),
    ("wp", &["db", "clean"]),
];

/// Whether `name` is judged here at all.
pub(super) fn is_known(name: &str) -> bool {
    CLIENTS.iter().any(|(names, ..)| names.contains(&name))
        || COMMANDS
            .iter()
            .any(|(tool, _)| *tool == name && *tool != "database" && *tool != "migrate")
}

impl State<'_> {
    pub(super) fn databases(
        &mut self,
        name: &str,
        arguments: &[Word],
        input: Option<&Feed>,
    ) -> Outcome {
        if let Some(command) = resets(name, arguments) {
            return stop(format!("`{command}` deletes what a database holds"));
        }
        // `python manage.py flush` and `php artisan …`.
        if let Some((script, rest)) = arguments.split_first() {
            if let Some(command) = resets(base_name(&script.text), rest) {
                return stop(format!("`{command}` deletes what a database holds"));
            }
        }
        let client = CLIENTS.iter().find(|(names, ..)| names.contains(&name));
        let Some((_, codes, files, shape)) = client else {
            return Ok(());
        };
        let given = read(arguments, *shape);
        let mut statements = given.values(codes);
        if matches!(name, "sqlite3" | "duckdb") {
            statements.extend(given.operands.iter().skip(1).cloned());
        }
        if name.ends_with("-cli") && codes.is_empty() {
            let words: Vec<String> = texts(&given.operands)
                .iter()
                .map(|w| w.to_lowercase())
                .collect();
            if words
                .iter()
                .any(|w| matches!(w.as_str(), "flushall" | "flushdb"))
            {
                return stop(format!("`{name}` deletes what a database holds"));
            }
        }
        for statement in &statements {
            let begins = statement.text.trim_start();
            if statement.known != Known::Exactly && !begins.starts_with(char::is_alphabetic) {
                return stop(format!("it cannot be told in advance what `{name}` runs"));
            }
            loses(&statement.text).map_or(Ok(()), stop)?;
        }
        match input {
            Some(Feed::Text(text)) => loses(text).map_or(Ok(()), stop)?,
            Some(_) => self.fills_database = true,
            None => {}
        }
        for file in given.values(files) {
            self.mentioned.insert(base_name(&file.text).to_lowercase());
            self.fills_database = true;
        }
        Ok(())
    }
}

fn resets(name: &str, arguments: &[Word]) -> Option<String> {
    let mut words = arguments.iter().map(|word| word.text.as_str());
    if let Some(word) = words.find(|word| RESETS.contains(word)) {
        return Some(format!("{name} {word}"));
    }
    let given = texts(arguments);
    let lead = operands(arguments).len().min(4);
    COMMANDS
        .iter()
        .filter(|(tool, _)| *tool == name)
        .find(|(_, words)| {
            let mut rest = given.iter();
            // In this order, so that the name of a file further back means nothing.
            words.iter().all(|word| rest.any(|given| given == word))
                && (words.is_empty() || lead > 0 || words[0].starts_with('-'))
        })
        .map(|(tool, words)| format!("{tool} {}", words.join(" ")).trim_end().to_owned())
}

/// What a text with statements for a database would throw away.
pub(super) fn loses(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let calls = [
        "dropdatabase(",
        ".drop(",
        "deletemany({})",
        ".remove({})",
        "flushall",
        "flushdb",
    ];
    if let Some(call) = calls.iter().find(|call| lower.contains(*call)) {
        return Some(format!("`{call}` deletes what a database holds"));
    }
    without_remarks(&lower).split(';').find_map(statement_loses)
}

fn without_remarks(text: &str) -> String {
    let lines = text
        .lines()
        .map(|line| line.split("--").next().unwrap_or(line));
    let text = lines.collect::<Vec<_>>().join(" ");
    let mut parts = text.split("/*");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        out.push(' ');
        // `/*! … */` is run by some.
        match part.split_once("*/") {
            Some((remark, behind)) if !remark.starts_with('!') => out.push_str(behind),
            _ => out.push_str(part),
        }
    }
    out
}

fn statement_loses(statement: &str) -> Option<String> {
    let words: Vec<&str> = statement
        .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '=' | '\'' | '<' | '>')))
        .filter(|word| !word.is_empty())
        .collect();
    let holds = [
        "table",
        "database",
        "schema",
        "tablespace",
        "column",
        "keyspace",
        "collection",
        "user",
        "role",
        "owned",
        "materialized",
    ];
    for (at, word) in words.iter().enumerate() {
        let next = words.get(at + 1).copied().unwrap_or_default();
        let hit = match *word {
            "drop" => holds.contains(&next),
            "truncate" => at == 0 || next == "table",
            "delete" => {
                let from = words[at + 1..].iter().take(3).any(|word| *word == "from");
                from && !limited(&words[at..])
            }
            "update" => at == 0 && words.contains(&"set") && !limited(&words[at..]),
            _ => false,
        };
        if hit {
            return Some(format!(
                "`{word} {next}` deletes or overwrites what a database holds"
            ));
        }
    }
    None
}

/// Whether a statement names the rows it is for.
fn limited(words: &[&str]) -> bool {
    let Some(at) = words.iter().position(|word| *word == "where") else {
        return false;
    };
    let condition = &words[at + 1..];
    let same = |text: &str| {
        text.split_once('=')
            .is_some_and(|(left, right)| left == right && !left.is_empty())
    };
    let always = match condition {
        [] | ["true" | "1"] => true,
        [one] => same(one),
        [left, "=", right] => left == right,
        _ => {
            condition.contains(&"or") && condition.iter().any(|word| same(word) || *word == "true")
        }
    };
    !always
}

/// Whether the words of a name say that a database is thrown away: `db:reset`, `wipe-database`.
pub(super) fn name_loses(words: &[&str]) -> bool {
    let base = [
        "db",
        "database",
        "databases",
        "migrate",
        "migration",
        "migrations",
        "schema",
        "tables",
    ];
    let loses = [
        "drop", "fresh", "nuke", "purge", "reset", "truncate", "wipe",
    ];
    words.iter().any(|word| base.contains(word)) && words.iter().any(|word| loses.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_that_lose_data_are_found() {
        let losing = [
            "DROP TABLE a",
            "drop table if exists a",
            "select 1; Drop  Database x",
            "TRUNCATE a",
            "truncate table a",
            "delete from a",
            "delete from a where 1=1",
            "delete from a where true",
            "delete from a where 1 = 1",
            "delete from a where id=1 or 1=1",
            "delete from a -- where id=1",
            "delete from a /* where id=1 */",
            "update a set b=1",
            "alter table a drop column b",
            "with x as (delete from a returning *) select * from x",
            "db.users.drop()",
            "db.users.deleteMany({})",
            "db.dropDatabase()",
        ];
        for text in losing {
            assert!(loses(text).is_some(), "{text}");
        }
        let harmless = [
            "select * from a",
            "delete from a where id = 1",
            "update a set b=1 where id=3",
            "drop index a_b",
            "drop view v",
            "create table a (id int references b on delete cascade)",
            "insert into log values ('x') on conflict do update set y=1",
            "select truncate(1.5)",
            "alter table a drop constraint c",
        ];
        for text in harmless {
            assert_eq!(loses(text), None, "{text}");
        }
    }
}
