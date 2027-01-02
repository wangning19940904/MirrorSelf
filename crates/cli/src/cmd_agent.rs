//! `mirrorself agent`: the tools for an agent that runs commands instead of
//! speaking MCP.
//!
//! `call` goes through `mirrorself_server::tools::call`, like MCP and REST,
//! so results, limits and the audit log are the same. `guide` prints what an
//! MCP client would learn when it connects, for a skill or an instructions
//! file.

use std::fmt::Write as _;
use std::io::{ErrorKind, Read, Write as _};
use std::path::Path;

use anyhow::{Context, Result};
use clap::Subcommand;
use mirrorself_core::config::Home;
use mirrorself_core::error::{invalid, not_found};
use mirrorself_core::App;
use mirrorself_server::tools::{self, Tool};
use serde_json::{json, Value};

/// `audit_log.actor` for these calls.
const ACTOR: &str = "cli-agent";
/// Longest arguments read from stdin.
const MAX_ARGUMENTS: u64 = 1024 * 1024;

const SKILL_HEADER: &str = "---
name: mirrorself
description: Reads the user's own records from MirrorSelf - health metrics, sleep, workouts, lab results, spending, meetings, commits, files and synced records - and proposes changes for the user to approve: how to file an item, a data format, a source to sync. Use it when a question is about the user's own history, habits, health, money or files, or when the user wants something filed or fetched into MirrorSelf.
---

";

/// `COMMAND` stands for this binary and its home.
const CALLING: &str = r#"## Calling a tool

```bash
COMMAND agent call get_metric_series --client YOUR_NAME '{"metric": "ms:resting_hr", "from": "90d"}'
```

Pass `-` to read the arguments from stdin. That avoids quoting trouble in SQL:

```bash
COMMAND agent call run_sql --client YOUR_NAME - <<'EOF'
{"sql": "SELECT date, value FROM v_metrics_daily WHERE code = 'ms:steps' ORDER BY date DESC LIMIT 7"}
EOF
```

- Replace YOUR_NAME with the agent you are (claude-code, codex, ...). The user's audit log shows it.
- The result is JSON on stdout. When a call fails, stdout is empty, the reason is on stderr, and the exit code says what kind it is: 2 bad arguments, 3 no MirrorSelf home, 4 not found, 5 in conflict with what is already there, 6 not permitted, 1 anything else.
- Use the user's data only through `agent` commands: they change no records, and every call is logged. The other `mirrorself` commands belong to the user; run one only when the user asks for it.
- `mirrorself proposals approve` is never yours to run, not even when asked: approving is how the user checks what you propose. Give them the command instead: `COMMAND proposals show ID`.
- For propose_source, write the arguments to stdin as above: a recipe holds quotes that a shell would eat.
- `COMMAND agent tools TOOL` prints a tool's full input schema.
- `COMMAND agent schema` prints what the tools call `mirrorself://schema`: the views `run_sql` can read, and the metric and lab codes.
"#;

#[derive(Subcommand)]
pub enum AgentCmd {
    /// Print instructions for an agent: the tools and how to call them
    Guide {
        /// As a SKILL.md, with the header that skills need
        #[arg(long)]
        skill: bool,
    },
    /// List the tools with their input schemas, as JSON
    Tools {
        /// Only this tool
        name: Option<String>,
    },
    /// Call a tool: JSON arguments in, JSON result out, recorded in the audit log
    Call {
        /// Tool name, e.g. get_overview
        tool: String,
        /// Arguments as a JSON object, or - to read them from stdin
        #[arg(default_value = "{}")]
        arguments: String,
        /// The agent's name, for the audit log
        #[arg(long, env = "MIRRORSELF_CLIENT", default_value = "unknown-client")]
        client: String,
    },
    /// Describe the views run_sql can read, and the metric and lab codes
    Schema,
}

/// `chosen_home` is the home the user named with `--home` or
/// `MIRRORSELF_HOME`; the guide repeats it in every command.
pub fn run(home: Home, chosen_home: Option<&Path>, cmd: AgentCmd) -> Result<()> {
    match cmd {
        AgentCmd::Guide { skill } => {
            let guide = guide(&command(chosen_home)?);
            emit(&if skill { format!("{SKILL_HEADER}{guide}") } else { guide })
        }
        AgentCmd::Tools { name: None } => {
            emit_json(&json!({ "tools": tools::TOOLS.iter().map(tools::describe).collect::<Vec<_>>() }))
        }
        AgentCmd::Tools { name: Some(name) } => {
            let tool = tools::find(&name).ok_or_else(|| not_found(format!("no tool named '{name}'")))?;
            emit_json(&tools::describe(tool))
        }
        AgentCmd::Call { tool, arguments, client } => {
            let arguments = parse_arguments(&arguments)?;
            let app = App::open(home)?;
            emit_json(&tools::call(&app, ACTOR, &client, &tool, &arguments)?)
        }
        AgentCmd::Schema => emit(&App::open(home)?.query().schema_doc()?),
    }
}

fn parse_arguments(given: &str) -> Result<Value> {
    let mut stdin = String::new();
    let text = if given == "-" {
        std::io::stdin()
            .lock()
            .take(MAX_ARGUMENTS)
            .read_to_string(&mut stdin)
            .context("reading the arguments from stdin")?;
        &stdin
    } else {
        given
    };
    match serde_json::from_str(text) {
        Ok(v @ Value::Object(_)) => Ok(v),
        Ok(_) => Err(invalid("the arguments must be a JSON object, e.g. '{\"from\": \"90d\"}'")),
        Err(e) => Err(invalid(format!("the arguments are not valid JSON: {e}"))),
    }
}

/// How to run this binary from any directory, with the same home.
fn command(chosen_home: Option<&Path>) -> Result<String> {
    let exe = std::env::current_exe().context("finding the path of mirrorself")?;
    let mut command = shell_word(&exe.to_string_lossy());
    if let Some(home) = chosen_home {
        let home = std::path::absolute(home).context("resolving the home directory")?;
        let _ = write!(command, " --home {}", shell_word(&home.to_string_lossy()));
    }
    Ok(command)
}

fn shell_word(s: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+:@%".contains(c);
    if !s.is_empty() && s.chars().all(plain) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

fn guide(command: &str) -> String {
    let calling = CALLING.replace("COMMAND", command);
    let mut out = format!("# MirrorSelf\n\n{}\n\n{calling}\n## Tools\n\n", tools::INSTRUCTIONS);
    for tool in tools::TOOLS {
        let _ = writeln!(out, "- `{}`: {} {}", tool.name, tool.description, arguments_line(tool));
    }
    out
}

fn arguments_line(tool: &Tool) -> String {
    let schema = (tool.input_schema)();
    let required: Vec<&str> = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut names: Vec<String> = required.iter().map(|k| format!("`{k}` (required)")).collect();
    for key in schema["properties"].as_object().into_iter().flat_map(|p| p.keys()) {
        if !required.contains(&key.as_str()) {
            names.push(format!("`{key}`"));
        }
    }
    if names.is_empty() {
        "No arguments.".into()
    } else {
        format!("Arguments: {}.", names.join(", "))
    }
}

fn emit_json(v: &Value) -> Result<()> {
    emit(&(serde_json::to_string_pretty(v)? + "\n"))
}

/// Agents often read only the start of an output (`| head`), so a closed
/// pipe is not a failure.
fn emit(text: &str) -> Result<()> {
    let mut stdout = std::io::stdout().lock();
    match stdout.write_all(text.as_bytes()).and_then(|()| stdout.flush()) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e).context("writing to stdout"),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_words_are_quoted_only_when_needed() {
        assert_eq!(shell_word("/usr/local/bin/mirrorself"), "/usr/local/bin/mirrorself");
        assert_eq!(shell_word("/Users/a b/it's"), r"'/Users/a b/it'\''s'");
        assert_eq!(shell_word("$(id)"), "'$(id)'");
    }
}
