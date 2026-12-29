//! The agent behind an editor: the Agent Client Protocol over a byte stream.
//!
//! An editor starts the program, writes JSON-RPC messages to its standard input and reads
//! them from its standard output, one per line. This crate is the other end: it opens
//! sessions, runs turns of [`codevello_agent::AgentEngine`] and reports what happens, and it
//! asks the editor's user for every approval the policy requires. The editor draws; nothing it
//! sends can loosen the policy.
//!
//! Conversations are saved while they run. An editor lists them with `session/list`, opens one
//! again with `session/load`, which replays it, or `session/resume`, which does not, and
//! removes one with `session/delete`.
//!
//! The protocol is version 1 as published at <https://agentclientprotocol.com> (schema
//! 1.39). What it has no word for, such as setting up a model connection, is offered as
//! methods under [`EXTENSION_PREFIX`] and advertised at `initialize`, so an editor that does
//! not know them never has to. `docs/editor-protocol.md` describes them.

mod attach;
mod changes;
mod chats;
mod commands;
mod connections;
mod context;
mod discovery;
mod files;
mod hub;
mod mcp;
mod mcp_draft;
mod mcp_import;
mod mcp_view;
mod messages;
mod options;
mod prompt;
mod protocol;
mod rpc;
mod server;
mod session;
mod settings;
mod transcript;
mod turn;
mod wire;
mod workbench;

pub use server::{serve, Connect, Host};
pub use wire::MAX_MESSAGE_BYTES;

/// The protocol version this side speaks: a single number that only breaking changes raise.
pub const PROTOCOL_VERSION: u16 = 1;

/// Methods outside the protocol start with this; an editor that does not know one answers
/// "method not found" or, for a notification, ignores it.
pub const EXTENSION_PREFIX: &str = "_codevello/";

/// The key of this agent's entries in `_meta`, where the protocol leaves room for them.
pub const META_PREFIX: &str = "codevello/";
