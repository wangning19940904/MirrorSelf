//! The tools that let an agent propose a change, and see what became of it
//! (`docs/proposals.md`). Checking and storing is `mirrorself_core::proposals`;
//! this module is what an agent sees of it. There is no tool that approves.

use anyhow::Result;
use mirrorself_core::enrich::review::EDIT_TYPES;
use mirrorself_core::error::invalid;
use mirrorself_core::proposals::{self, Draft, Filing, ListQuery, MAX_PACK_BYTES, MAX_REASON_CHARS};
use mirrorself_core::sync::{RecipeDef, KIND_CLI_RESPONSE, KIND_MCP_RESPONSE};
use mirrorself_core::App;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::tools::{args, Tool};

const SCOPE_READ: &str = "proposals:read";
pub const SCOPE_WRITE: &str = "proposals:write";

pub const FILING: Tool = Tool {
    name: "propose_filing",
    title: "Propose how to file an item",
    description: "Proposes what an item is: its type, subtype, title, date and place, and optionally its values as a record in one of the user's data formats. Give only what the item's own content shows; fields you leave out stay as they are. One item per call. Nothing changes until the user approves it.",
    scope: SCOPE_WRITE,
    input_schema: filing_schema,
};

pub const FORMAT: Tool = Tool {
    name: "propose_format",
    title: "Propose a data format",
    description: "Proposes a schema pack: a TOML file that defines a data format, or teaches MirrorSelf lab analytes. Read mirrorself://schema first and prefer a format that exists. A pack with the name of an existing one replaces that file, so send it in full. Nothing changes until the user approves it.",
    scope: SCOPE_WRITE,
    input_schema: format_schema,
};

pub const SOURCE: Tool = Tool {
    name: "propose_source",
    title: "Propose a source to sync",
    description: "Proposes one sync recipe: a command to run or an MCP tool to call on a schedule, whose answers MirrorSelf then keeps. Only for sources that are read, never ones that change something. Run it by hand first if you can, and propose exactly what worked. MirrorSelf runs nothing until the user approves it. A recipe with the name of one the user approved earlier replaces it.",
    scope: SCOPE_WRITE,
    input_schema: source_schema,
};

pub const LIST: Tool = Tool {
    name: "list_proposals",
    title: "Proposals and decisions",
    description: "What agents proposed, newest first, and what the user decided: pending, approved or rejected, with the user's reason. Pass an id to get that proposal's full content, for example to correct one that was rejected.",
    scope: SCOPE_READ,
    input_schema: list_schema,
};

fn reason() -> Value {
    json!({
        "type": "string", "minLength": 1, "maxLength": MAX_REASON_CHARS,
        "description": "Why, in a sentence or two of your own, for the user who decides"
    })
}

fn filing_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "item_id": { "type": "string", "pattern": "^item_[0-9a-f]+$", "description": "The item's id, as query_items returns it" },
            "type": { "type": "string", "enum": EDIT_TYPES, "description": "What kind of file it is" },
            "subtype": { "type": "string", "pattern": "^[a-z0-9_]{1,40}$",
                         "description": "What it is about, in one lower-case name: receipt, itinerary, ticket, chat, invoice. Reuse the subtypes the user's items already have" },
            "title": { "type": "string", "maxLength": 200, "description": "A short title a person would give it" },
            "date": { "type": "string",
                      "description": "When what it shows happened: YYYY-MM-DD, or YYYY-MM-DDTHH:MM:SS, with an offset (+08:00) only if you know it. Not the day it was uploaded" },
            "place": { "type": "string", "maxLength": 200, "description": "Where it happened, as the item names it" },
            "collection": { "type": "string", "description": "The id of a data format listed in mirrorself://schema, to also keep the item as a record there. Needs values" },
            "values": { "type": "object", "description": "The record's values by field name, with the fields and types the format defines. Leave out what the item does not show" },
            "reason": reason()
        },
        "required": ["item_id", "reason"],
        "additionalProperties": false
    })
}

fn format_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "pack": {
                "type": "string", "maxLength": MAX_PACK_BYTES,
                "description": "The whole TOML file. It starts with name (a-z, 0-9, '.', '_', '-') and version, then holds [[collection]] tables (a kind of record with typed fields), [[analyte]] tables (a lab test), or both. A collection looks like: [[collection]] id = \"book\", display = \"Book\", category = \"media\", key = [\"isbn\"], time = \"finished_on\", title = \"name\", followed by one [[collection.field]] per field: id = \"name\", type = \"text\", display = \"Title\", required = true. Types are text, integer, number, money, date, datetime and boolean; money may set currency = \"CNY\", text may set choices. key (what makes two records the same one) and time are optional. An analyte looks like: [[analyte]] code = \"2986-8\" (LOINC, or local:<slug>), display = \"Testosterone\", aliases = [\"TESTO\"], unit = \"nmol/L\", other_units = { \"ng/dL\" = 0.0347 }. Keys it does not know and names that are taken are refused, with the reason."
            },
            "reason": reason()
        },
        "required": ["pack", "reason"],
        "additionalProperties": false
    })
}

/// Where the value of a collection's field comes from (`FieldSource`).
fn field_source() -> Value {
    json!({
        "description": "A path, such as buyer.name, or an object that says more",
        "anyOf": [
            { "type": "string" },
            {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Where the value is. Give this or value" },
                    "value": { "type": ["string", "number", "boolean"], "description": "The same value for every record" },
                    "currency": { "type": "string", "description": "For money: the currency of every amount, such as CNY" },
                    "currency_path": { "type": "string", "description": "For money: where the currency is in the record" },
                    "minor_units": { "type": "boolean", "description": "For money: true if the amount counts cents (1280 is 12.80)" }
                },
                "additionalProperties": false
            }
        ]
    })
}

fn source_schema() -> Value {
    let text = |description: &str| json!({ "type": "string", "description": description });
    let env = json!({ "type": "object", "additionalProperties": { "type": "string" },
                      "description": "Extra environment variables. A secret is written ${secret:<name>}, never its value" });
    let mut cli = json!({
        "type": "object", "description": "With adapter cli: the program to run",
        "properties": {
            "program": text("A bare name on PATH, or a full path. Run without a shell: no pipes, no ~, no variables"),
            "args": { "type": "array", "items": { "type": "string" },
                      "description": "One string per argument. May use {{since}}, {{until}}, {{since_date}}, {{until_date}}, {{since_unix}}, {{until_unix}} for the span of time to fetch. Never a secret: other programs can read arguments" }
        },
        "required": ["program"], "additionalProperties": false
    });
    cli["properties"]["env"] = env.clone();
    let mut mcp = json!({
        "type": "object", "description": "With adapter mcp: the server, and the one tool to call. Give url or command",
        "properties": {
            "url": text("A streamable HTTP server: https://…, or http:// on this computer only"),
            "bearer_secret": text("With url: the name of the stored secret to send as a bearer token"),
            "headers": { "type": "object", "additionalProperties": { "type": "string" },
                         "description": "With url: extra HTTP headers. A secret is written ${secret:<name>}" },
            "command": text("A stdio server: a bare name on PATH, or a full path"),
            "args": { "type": "array", "items": { "type": "string" }, "description": "With command: its arguments, without placeholders" },
            "tool": text("The tool to call. Its server must mark it readOnlyHint: true, or every run is refused"),
            "arguments": { "type": "object", "description": "The tool's arguments. Strings may use the same placeholders as cli.args" }
        },
        "required": ["tool"], "additionalProperties": false
    });
    mcp["properties"]["env"] = env;
    json!({
        "type": "object",
        "properties": {
            "recipe": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$", "description": "A short name for the source, such as github-commits" },
                    "adapter": { "type": "string", "enum": ["cli", "mcp"] },
                    "source": { "type": "string", "pattern": "^[a-z0-9][a-z0-9_]{0,63}$", "description": "The service the data is from, such as github" },
                    "kind": { "type": "string",
                              "description": format!("{KIND_CLI_RESPONSE} for adapter cli and {KIND_MCP_RESPONSE} for adapter mcp, which keep each record as an item; or a kind MirrorSelf has its own reader for, such as feishu_calendar_events") },
                    "interval": text("How often to fetch: 15m, 1h, 1d. At least 1m"),
                    "lookback": text("How far back the first run reaches. Default 7d"),
                    "overlap": text("How much of the time already fetched each run asks for again, to catch late changes, such as 1d. Default none"),
                    "cursor_format": text("strftime format of {{since}} and {{until}}. Default %Y-%m-%dT%H:%M:%SZ"),
                    "utc_offset": text("The offset those times and the records' days are in, such as +08:00. Default +00:00"),
                    "timeout": text("How long one run may take. Default 120s"),
                    "max_bytes": { "type": "integer", "minimum": 1, "description": "The largest answer to keep. Default 16 MiB" },
                    "cli": cli,
                    "mcp": mcp,
                    "items": {
                        "type": "object",
                        "description": "Where things are in a JSON answer. Paths are object keys joined by dots, such as commit.author.date",
                        "properties": {
                            "records": text("Path to the list of records. Leave it out if the answer is the list itself"),
                            "key_field": text("Path in a record to what identifies it. Set it, or a record fetched twice becomes two items"),
                            "title_field": text("Path to the title"),
                            "text_field": text("Path to the text"),
                            "time_field": text("Path to when it happened: RFC 3339, YYYY-MM-DD or Unix time"),
                            "end_field": text("Path to when it ended"),
                            "updated_field": text("Path to when the source last changed it"),
                            "subtype": text("What each record is, such as github_commit"),
                            "category": text("One of the user's categories: work, finance, documents, media, activity, sleep"),
                            "collection": text("The id of a data format listed in mirrorself://schema, to also keep each record there. Needs fields"),
                            "fields": { "type": "object", "additionalProperties": field_source(),
                                        "description": "With collection: for each of its fields, where the value is in a record. Map every required field, and the key fields unless key_field is set" }
                        },
                        "additionalProperties": false
                    },
                    "github": {
                        "type": "object", "description": "Only with source github: keep what this login wrote",
                        "properties": { "login": { "type": "string" } }, "additionalProperties": false
                    }
                },
                "required": ["name", "adapter", "source", "kind", "interval"],
                "additionalProperties": false
            },
            "reason": reason()
        },
        "required": ["recipe", "reason"],
        "additionalProperties": false
    })
}

fn list_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "state": { "type": "string", "enum": [proposals::PENDING, proposals::APPROVED, proposals::REJECTED] },
            "id": { "type": "string", "description": "One proposal (prop_…), with its content" },
            "limit": { "type": "integer", "minimum": 1, "maximum": 1000, "default": 100 }
        },
        "additionalProperties": false
    })
}

/// Runs the tool if it is one of these.
pub fn call(app: &App, agent: &str, surface: &str, tool: &Tool, arguments: &Value) -> Option<Result<Value>> {
    let name = tool.name;
    let propose = |draft: &dyn Fn(Value) -> Result<Draft>| {
        let mut rest = arguments.clone();
        let reason = rest.as_object_mut().and_then(|o| o.remove("reason"));
        let Some(Value::String(reason)) = reason else {
            return Err(invalid(format!("{name} needs a 'reason': why you propose this, in a sentence, for the user who decides")));
        };
        proposals::propose(app, draft(rest)?, &reason, agent, surface)
    };
    Some(match name {
        "propose_filing" => propose(&|rest| Ok(Draft::Filing(args::<Filing>(name, &rest)?))),
        "propose_format" => propose(&|rest| Ok(Draft::Format { pack: only(name, "pack", rest)? })),
        "propose_source" => propose(&|rest| Ok(Draft::Source(Box::new(only::<RecipeDef>(name, "recipe", rest)?)))),
        "list_proposals" => args::<ListQuery>(name, arguments).and_then(|q| proposals::list(app.conn(), &q)),
        _ => return None,
    })
}

/// The one argument a tool takes besides `reason`.
fn only<T: DeserializeOwned>(tool: &str, key: &str, mut rest: Value) -> Result<T> {
    let value = rest.as_object_mut().and_then(|o| o.remove(key));
    let value = value.ok_or_else(|| invalid(format!("{tool} needs '{key}'")))?;
    if let Some(other) = rest.as_object().and_then(|o| o.keys().next()) {
        return Err(invalid(format!("bad arguments for {tool}: unknown field `{other}`, expected `{key}` and `reason`")));
    }
    serde_json::from_value(value).map_err(|e| invalid(format!("bad arguments for {tool}: {key}: {e}")))
}

#[cfg(test)]
mod tests {
    use mirrorself_core::sync::recipe::{CliDef, FieldRule, GithubDef, ItemRules, McpDef};

    use super::*;

    /// The keys a type accepts, from what it says about one it does not.
    fn keys<T: DeserializeOwned>() -> Vec<String> {
        let message = match serde_json::from_value::<T>(json!({ "?": 0 })) {
            Ok(_) => panic!("unknown keys must be refused"),
            Err(e) => e.to_string(),
        };
        let (_, expected) = message.split_once("expected ").expect("the message lists the keys");
        let mut keys: Vec<String> = expected.split('`').skip(1).step_by(2).map(String::from).collect();
        keys.sort();
        keys
    }

    fn properties(schema: &Value) -> Vec<String> {
        schema["properties"].as_object().unwrap().keys().cloned().collect()
    }

    /// An agent can only use what its schema names, so a key added to a
    /// recipe or a filing belongs in the schema as well.
    #[test]
    fn the_schemas_name_every_key_the_code_reads() {
        let recipe = source_schema()["properties"]["recipe"].clone();
        assert_eq!(properties(&recipe), keys::<RecipeDef>());
        assert_eq!(properties(&recipe["properties"]["cli"]), keys::<CliDef>());
        assert_eq!(properties(&recipe["properties"]["mcp"]), keys::<McpDef>());
        assert_eq!(properties(&recipe["properties"]["items"]), keys::<ItemRules>());
        assert_eq!(properties(&recipe["properties"]["github"]), keys::<GithubDef>());
        assert_eq!(properties(&field_source()["anyOf"][1]), keys::<FieldRule>());
        assert_eq!(properties(&list_schema()), keys::<ListQuery>());
        let mut filing = keys::<Filing>();
        filing.push("reason".into());
        filing.sort();
        assert_eq!(properties(&filing_schema()), filing);
    }
}
