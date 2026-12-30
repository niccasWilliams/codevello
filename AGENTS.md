# Agent guidelines

Rules for AI agents working in this repository, and a quick reference for humans.
Codevello loads this file itself when it is started here.

## Ground rules

- Keep the source neutral: no internal URLs, company names, credentials or real customer data.
- Credentials live in the OS credential store (`codevello-auth`), never in config files, `.env` or logs.
- A file change is shown as a diff and written atomically only after the user approved it.
  Do not add a code path that reaches the disk, the shell or an MCP server around `PolicyEngine`.
- User-facing text, comments and documentation are English.

## Before a change is done

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Code style

- Small functions with one job. Prefer removing code to adding it; no abstraction without a second user.
- Comments explain why, never what.
- Library crates return typed errors (`thiserror`); only the binary crate uses `anyhow`.
- No `unwrap()` outside tests, no `unsafe`.
- New behaviour comes with a test that would fail without it.

## Layout

| Crate | Responsibility |
| --- | --- |
| `codevello-core` | Configuration layers, policy engine, themes, secret redaction, sessions |
| `codevello-auth` | OS credential store, OAuth 2.0 with PKCE |
| `codevello-llm` | Model providers: OpenAI-compatible, Anthropic, offline demo |
| `codevello-process` | Starting a command and ending it with everything it started |
| `codevello-mcp` | MCP client over stdio and streamable HTTP |
| `codevello-tools` | Built-in tools: file access, search, edits, shell |
| `codevello-gitlab` | GitLab pipeline files: reading, merging across local repositories, language server |
| `codevello-terraform` | Terraform: its files, what a plan changes, names and dangers of resource types |
| `codevello-repo` | What a repository is: environment, map, versions it takes from others |
| `codevello-git` | Branches: where one stands, the way to the main branch, changes shown before they are made |
| `codevello-forge` | The API of a GitLab server: pipelines, logs, protection, tags, files, packages |
| `codevello-agent` | System prompt and the tool loop |
| `codevello-tui` | Terminal interface |
| `codevello-acp` | The agent for editors: Agent Client Protocol over standard input and output |
| `codevello-cli` | The `codevello` binary and its subcommands |

`editors/vscode` holds the VS Code extension (TypeScript). It starts `codevello acp`, draws
what the program reports and passes the user's answers back. It runs no command, writes no
project file and decides nothing: a rule belongs in the crates above, never in the extension.

A crate depends only on crates listed above it: `core` knows nothing about the others, and
nothing depends on `tui`, `acp` or `cli`. `tui` and `acp` are two surfaces of the same engine
and do not know each other.
