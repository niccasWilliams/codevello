//! Append-only JSON Lines log of MCP tool calls.

use codevello_core::UtcTime;
use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

/// Metadata of one call. Arguments, results and credentials are never recorded.
#[derive(Debug, Clone, Serialize)]
pub struct AuditEntry {
    pub timestamp: UtcTime,
    pub server: String,
    pub tool: String,
    pub status: &'static str,
    pub duration_ms: u64,
}

#[derive(Debug, Clone)]
pub struct AuditLogger {
    enabled: bool,
    path: PathBuf,
}

impl AuditLogger {
    pub fn new(enabled: bool, path: PathBuf) -> Self {
        Self { enabled, path }
    }

    /// A failing log must not fail the tool call it describes, so errors are only traced.
    pub fn record(&self, entry: &AuditEntry) {
        if !self.enabled {
            return;
        }
        if let Err(err) = self.append(entry) {
            tracing::warn!(path = %self.path.display(), "cannot write MCP audit log: {err}");
        }
    }

    fn append(&self, entry: &AuditEntry) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);

        let mut line = serde_json::to_vec(entry)?;
        line.push(b'\n');
        // One write per entry, so concurrent sessions cannot interleave lines.
        options.open(&self.path)?.write_all(&line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn entry(tool: &str) -> AuditEntry {
        AuditEntry {
            timestamp: UtcTime::now(),
            server: "docs".into(),
            tool: tool.into(),
            status: "ok",
            duration_ms: 12,
        }
    }

    #[test]
    fn appends_one_json_line_per_call_with_metadata_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs/audit.jsonl");
        let logger = AuditLogger::new(true, path.clone());

        logger.record(&entry("search"));
        logger.record(&entry("fetch"));

        let log = fs::read_to_string(&path).unwrap();
        let lines: Vec<Value> = log
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1]["tool"], "fetch");
        let mut keys: Vec<&str> = lines[0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["duration_ms", "server", "status", "timestamp", "tool"]
        );
    }

    #[test]
    fn disabled_logger_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.jsonl");

        AuditLogger::new(false, path.clone()).record(&entry("search"));

        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn log_file_is_private_to_the_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.jsonl");

        AuditLogger::new(true, path.clone()).record(&entry("search"));

        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
