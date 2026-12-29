//! Data that is thrown away in a database, which nothing brings back.

use super::line::{Feed, Known, Word};
use super::options::{base_name, operands, read, texts, Shape};
use super::{requests, stop, Outcome, State};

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
    "flywayClean", "flyway:clean", "flyway-clean", "liquibase:dropAll", "schema:fresh", "migration:fresh", "sqlflush",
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
    ("dropuser", &[]),
    ("dotnet", &["ef", "database", "update", "0"]),
    ("dotnet-ef", &["database", "update", "0"]),
    ("flask", &["db", "downgrade", "base"]),
    ("atlas", &["schema", "clean"]),
    ("atlas", &["schema", "apply", "--auto-approve"]),
    ("influx", &["delete"]),
    ("influx", &["bucket", "delete"]),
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

/// More clients. Every text they are given is taken for a statement.
#[rustfmt::skip]
const MORE_CLIENTS: &[&str] = &[
    "arangosh", "beeline", "bq", "cbq", "clickhouse", "clickhouse-local", "cypher-shell", "db2", "gel", "hive",
    "invoke-dbaquery", "invoke-sqlcmd", "isql", "ksql", "libsql", "litecli", "mycli", "mysqlsh", "osql", "presto",
    "rqlite", "snow", "spark-sql", "sqlplus", "surreal", "trino", "turso",
];

/// Whether `name` is judged here at all.
pub(super) fn is_known(name: &str) -> bool {
    CLIENTS.iter().any(|(names, ..)| names.contains(&name))
        || MORE_CLIENTS.contains(&name)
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
        self.frameworks(name, arguments, input)?;
        let is_client =
            CLIENTS.iter().any(|(names, ..)| names.contains(&name)) || MORE_CLIENTS.contains(&name);
        let loaders = [
            "pg_restore",
            "createdb",
            "createuser",
            "mongorestore",
            "mongoimport",
            "mysqlimport",
        ];
        self.far_database = (is_client || loaders.contains(&name))
            && !matches!(name, "sqlite3" | "duckdb" | "bq")
            && requests::servers(arguments).iter().any(requests::is_away);
        if self.far_database && loaders.contains(&name) {
            return changes_far(name);
        }
        if name == "pg_restore" {
            let shape = Shape {
                letters: "dhpUnNtTIPSLjF",
                longs: &[
                    "--dbname",
                    "--host",
                    "--port",
                    "--username",
                    "--schema",
                    "--table",
                ],
            };
            if read(arguments, shape).has(&["-c", "--clean"]) {
                return stop("`pg_restore --clean` deletes what a database holds");
            }
        }
        if MORE_CLIENTS.contains(&name) {
            return self.any_client(name, arguments, input);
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
            let reads = |word: &String| REDIS_READS.contains(&word.as_str());
            if self.far_database && words.first().is_some_and(|word| !reads(word)) {
                return changes_far(name);
            }
        }
        for statement in &statements {
            if self.far_database && statement.known != Known::Exactly {
                return changes_far(name);
            }
            let begins = statement.text.trim_start();
            if statement.known != Known::Exactly && !begins.starts_with(char::is_alphabetic) {
                return stop(format!("it cannot be told in advance what `{name}` runs"));
            }
            self.states(name, &statement.text)?;
        }
        self.is_fed(name, input)?;
        for file in given.values(files) {
            if self.far_database {
                return changes_far(name);
            }
            self.mentioned.insert(base_name(&file.text).to_lowercase());
            self.fills_database = true;
        }
        Ok(())
    }
}

impl State<'_> {
    /// One statement, or a command of the client itself.
    fn states(&mut self, name: &str, statement: &str) -> Outcome {
        loses(statement).map_or(Ok(()), stop)?;
        if self.far_database && writes(statement) {
            return changes_far(name);
        }
        let begins = statement.trim_start();
        if let Some(file) = begins
            .strip_prefix(".read ")
            .or(begins.strip_prefix("\\i "))
        {
            self.mentioned
                .insert(base_name(file.trim().trim_matches(['"', '\''])).to_lowercase());
            self.fills_database = true;
        }
        let shells = [".shell", ".system", "\\!"];
        if shells.iter().any(|sign| begins.starts_with(sign)) {
            return stop(format!("`{name}` is told to run another program"));
        }
        Ok(())
    }

    fn is_fed(&mut self, name: &str, input: Option<&Feed>) -> Outcome {
        match input {
            Some(Feed::Text(text)) => text
                .clone()
                .lines()
                .chain([text.as_str()])
                .try_for_each(|line| self.states(name, line)),
            Some(_) if self.far_database => changes_far(name),
            Some(_) => {
                self.fills_database = true;
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn any_client(&mut self, name: &str, arguments: &[Word], input: Option<&Feed>) -> Outcome {
        for (at, word) in arguments.iter().enumerate() {
            self.states(name, &word.text)?;
            let option = word.text.to_lowercase();
            if matches!(option.as_str(), "-f" | "--file" | "-i" | "-inputfile") {
                if self.far_database {
                    return changes_far(name);
                }
                if let Some(file) = arguments.get(at + 1) {
                    self.mentioned.insert(base_name(&file.text).to_lowercase());
                    self.fills_database = true;
                }
            }
        }
        self.is_fed(name, input)
    }

    /// Consoles of frameworks, which take a program or statements.
    fn frameworks(&mut self, name: &str, arguments: &[Word], input: Option<&Feed>) -> Outcome {
        let given = texts(arguments);
        let has = |word: &str| given.contains(&word);
        let is_manage =
            name == "manage.py" || given.first().is_some_and(|t| t.ends_with("manage.py"));
        let is_artisan = name == "artisan" || given.first().is_some_and(|t| t.ends_with("artisan"));
        let statements = (is_manage && has("dbshell"))
            || (name == "rails" && (has("dbconsole") || has("db")))
            || (name == "prisma" && has("execute"));
        if statements {
            return self.any_client(name, arguments, input);
        }
        let first = given.first().copied().unwrap_or_default();
        let code = (is_manage && has("shell"))
            || (is_artisan && has("tinker"))
            || (name == "rails" && matches!(first, "runner" | "r" | "console" | "c"));
        if !code {
            return Ok(());
        }
        for word in arguments
            .iter()
            .filter(|word| word.text.contains(['.', '(', ':']))
        {
            let text = word.text.strip_prefix("--execute=").unwrap_or(&word.text);
            loses_in_code(text).map_or(Ok(()), stop)?;
        }
        if let Some(Feed::Text(text)) = input {
            loses_in_code(text).map_or(Ok(()), stop)?;
        }
        Ok(())
    }
}

fn changes_far(name: &str) -> Outcome {
    stop(format!("`{name}` may change a database on another machine"))
}

/// What only looks at a database of Redis.
#[rustfmt::skip]
const REDIS_READS: &[&str] = &[
    "bitcount", "cluster", "command", "dbsize", "dump", "echo", "exists", "get", "getrange", "hexists", "hget",
    "hgetall", "hkeys", "hlen", "hmget", "hscan", "hvals", "info", "keys", "lastsave", "latency", "lindex", "llen",
    "lrange", "memory", "mget", "monitor", "object", "ping", "pttl", "randomkey", "role", "scan", "scard", "sismember",
    "slowlog", "smembers", "sscan", "strlen", "subscribe", "time", "ttl", "type", "xinfo", "xlen", "xrange", "zcard",
    "zcount", "zrange", "zrangebyscore", "zrank", "zscan", "zscore",
];

/// Whether a statement changes anything, for SQL and the calls of MongoDB.
fn writes(text: &str) -> bool {
    let lower = text.to_lowercase();
    let dense: String = lower.split_whitespace().collect();
    let calls = [
        ".insert",
        ".update",
        ".delete",
        ".replaceone(",
        ".remove(",
        ".drop",
        ".bulkwrite(",
        ".create",
        ".rename",
        ".findoneand",
        ".findandmodify(",
        ".save(",
    ];
    if calls
        .iter()
        .any(|call| dense.contains(call) && dense.contains('('))
    {
        return true;
    }
    let verbs = [
        "alter", "call", "copy", "\\copy", "create", "delete", "do", "drop", "exec", "execute",
        "grant", "import", "insert", "load", "merge", "refresh", "reindex", "replace", "revoke",
        "truncate", "update", "upsert", "vacuum",
    ];
    let plain = without_remarks(&without_texts(&lower));
    plain.split([';', '\n']).any(|part| {
        let words: Vec<&str> = part
            .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')'))
            .filter(|word| !word.is_empty())
            .collect();
        let hidden = words.windows(2).any(|two| {
            matches!(two[1], "insert" | "update" | "delete" | "into")
                && !matches!(two[0], "for" | "no")
        });
        words.first().is_some_and(|word| {
            verbs.contains(word)
                || (hidden && matches!(*word, "with" | "explain" | "select" | "begin" | "if"))
        })
    })
}

fn resets(name: &str, arguments: &[Word]) -> Option<String> {
    let mut words = arguments.iter().map(|word| word.text.as_str());
    if let Some(word) = words.find(|word| {
        RESETS
            .iter()
            .any(|known| word.ends_with(known) && (word.len() == known.len() || word.contains(':')))
    }) {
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
        "deletemany()",
        ".remove({})",
        "flushall",
        "flushdb",
        "detachdelete",
    ];
    let dense: String = lower.split_whitespace().collect();
    if let Some(call) = calls.iter().find(|call| dense.contains(*call)) {
        return Some(format!("`{call}` deletes what a database holds"));
    }
    without_remarks(&without_texts(&lower))
        .split(';')
        .find_map(|statement| statement_loses(statement, false))
}

/// The statements without what stands in quotes, unless some of it may be run.
fn without_texts(text: &str) -> String {
    let runs = ["execute", "exec ", "exec(", "$$", "prepare"];
    let quotes = text.matches('\'').count();
    if quotes % 2 == 1
        || runs.iter().any(|sign| text.contains(sign))
        || text.trim_start().starts_with('\'')
    {
        return text.to_owned();
    }
    let kept: Vec<&str> = text.split('\'').step_by(2).collect();
    kept.join("''")
}

/// The same for a program in another language, where many words mean something else.
pub(super) fn loses_in_code(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let dense: String = lower.split_whitespace().collect();
    let calls = [
        "dropdatabase(",
        "deletemany({})",
        "deletemany()",
        ".flushall(",
        ".flushdb(",
        "delete_all",
        "destroy_all",
        "drop_all(",
        ".all().delete()",
        ".objects.delete()",
        "->truncate(",
        "::truncate(",
    ];
    if let Some(call) = calls.iter().find(|call| dense.contains(*call)) {
        return Some(format!("`{call}` deletes what a database holds"));
    }
    let unfiltered = |(at, _): (usize, &str)| {
        let call = dense[at..].split(';').next().unwrap_or_default();
        !call.contains(".where(")
    };
    if dense.match_indices("awaitdb.delete(").any(unfiltered) {
        return Some("`db.delete(` deletes what a database holds".to_owned());
    }
    let begins = |piece: &&str| {
        let piece = piece.trim_start();
        ["alter ", "delete ", "drop ", "truncate ", "update "]
            .iter()
            .any(|verb| piece.starts_with(verb))
    };
    let mut pieces = lower.split(['\'', '"', '`']).skip(1).filter(begins);
    lower
        .split(';')
        .find_map(|statement| statement_loses(statement, true))
        .or_else(|| {
            pieces.find_map(|piece| {
                let sql = [
                    "alter table",
                    "delete from",
                    "drop ",
                    "truncate ",
                    "update ",
                ];
                let is_sql = sql.iter().any(|verb| piece.trim_start().starts_with(verb))
                    && !piece.trim_start().starts_with("update ")
                    || piece.contains(" set ");
                is_sql
                    .then(|| statement_loses(piece, true).or_else(|| truncates(piece)))
                    .flatten()
            })
        })
}

/// `TRUNCATE users`, which needs no `table`: two words and hardly more.
fn truncates(piece: &str) -> Option<String> {
    let words: Vec<&str> = piece.split_whitespace().collect();
    let hit = words.first() == Some(&"truncate") && matches!(words.len(), 2..=4);
    hit.then(|| "`truncate` deletes what a database holds".to_owned())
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

/// `in_code` says that the words stand among those of a program.
fn statement_loses(statement: &str, in_code: bool) -> Option<String> {
    let words: Vec<&str> = statement
        .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '=' | '\'' | '<' | '>')))
        .map(|word| word.trim_matches('\''))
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
        "extension",
        "foreign",
        "function",
        "index",
        "partition",
        "policy",
        "procedure",
        "sequence",
        "temporary",
        "trigger",
        "type",
        "view",
    ];
    let mut alters = false;
    for (at, word) in words.iter().enumerate() {
        let next = words.get(at + 1).copied().unwrap_or_default();
        alters |= *word == "alter" && !in_code;
        let begins = at == 0 && !in_code;
        let hit = match *word {
            "drop" => holds.contains(&next) || begins || alters,
            "truncate" => begins || next == "table",
            "delete" => {
                let far = if in_code { 1 } else { 3 };
                let from = words[at + 1..].iter().take(far).any(|word| *word == "from");
                // `DELETE dbo.Logs` of SQL Server.
                let short = begins && !next.is_empty();
                (from || alters || short) && !limited(&words[at..])
            }
            "update" => begins && words.contains(&"set") && !limited(&words[at..]),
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
        [one] => same(one) || matches!(*one, "true" | "1"),
        [left, "=", right] => left == right,
        // The last two are true for every row that has a number.
        [] | [_, "is", "not", "null"] | [_, ">" | ">=", "0"] => true,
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
            "db.dropDatabase ()",
            "db.users.deleteMany( { } )",
            "db.users.deleteMany()",
            "drop index a_b",
            "drop view v",
            "alter table a drop b",
            "alter table a delete where 1",
            "delete from a where id is not null",
            "delete from a where id > 0",
            "delete dbo.Logs",
            "DELETE Orders",
            "do $$ begin execute 'drop table a'; end $$",
        ];
        for text in losing {
            assert!(loses(text).is_some(), "{text}");
        }
        let harmless = [
            "select * from a",
            "delete from a where id = 1",
            "update a set b=1 where id=3",
            "create table a (id int references b on delete cascade)",
            "insert into log values ('x') on conflict do update set y=1",
            "select truncate(1.5)",
        ];
        for text in harmless {
            assert_eq!(loses(text), None, "{text}");
        }
    }
}
