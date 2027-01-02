//! MirrorSelf access layer (architecture §8–9): the REST API and the MCP
//! server. Both, and the CLI's `agent` commands, call the same tools over
//! `QueryService`, so scopes, results and audit entries match whichever way
//! a client connects. `upload` adds the phone upload page and its pairing
//! flow; `console` the web console; `signin` Google sign-in and its sessions.

pub mod console;
mod front;
pub mod mcp;
mod propose;
pub mod rest;
mod signin;
pub mod tools;
pub mod upload;
