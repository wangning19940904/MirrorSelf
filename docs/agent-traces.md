# Agent conversations and memory

Status: built 2027-01-02 for Claude Code, Codex and hand-made bundles.
ATIF, ChatGPT and Claude.ai are [not built yet](#not-built-yet).
[examples/agent-bundles/](../examples/agent-bundles/) holds two bundles in
this format.

Your conversations with agents record what you asked for, decided and
corrected. An agent's memory records what it concluded about you. Both
belong in your vault, kept apart per agent, so that you can read, share,
export or delete one agent's data without touching another's.

## The format in one minute

An **agent bundle** is a folder, or a zip of one:

```text
travel-helper/
  agent.toml                  which agent this is
  conversations/              transcripts, as the product wrote them
    2026-12-20-kyoto.jsonl
  memory/                     what the agent remembers
    preferences.md
```

The smallest `agent.toml` is:

```toml
format = 1

[agent]
id = "travel-helper"
```

Files go in unchanged. You never convert anything: MirrorSelf reads each
product's own format, and when a parser improves, the next `process` re-reads
the originals.

There are two ways in, easiest first:

| You have | You do |
|---|---|
| An agent on this computer (Claude Code, Codex) | `mirrorself import agent --app claude-code`. It finds the files and builds the bundle. |
| Anything else | Make the folder above, zip it, upload it from the phone page or `mirrorself import agent <folder or zip>`. |

One zip may hold several bundles side by side. Every folder with an
`agent.toml` is one agent, so a full backup is a single file. Files outside
`conversations/` and `memory/` are not stored, and the import says how many.

## `agent.toml`

| Key | Required | Meaning |
|---|---|---|
| `format` | yes | `1`. |
| `taken_at` | no | When the files were copied, RFC 3339 with an offset. Default: the import time. |
| `agent.id` | yes | `a-z`, `0-9`, `.`, `_`, `-`. Everything is managed by this name. Importing the same id again updates that agent. |
| `agent.app` | no | The product that wrote the files: `claude-code`, `codex`, `chatgpt`, `claude-ai` or `other` (default). |
| `agent.name` | no | Display name. Default: the id. |
| `agent.note` | no | Your own description. |
| `conversations.format` | no | Names the transcript format when it cannot be detected (see below). |
| `memory.complete` | no | `true` when `memory/` holds everything the agent remembered at `taken_at`. Default `false`. See "Memory". |

Unknown keys are an error, as in schema packs.

### What counts as one agent

An agent is whatever has its own memory and that you would share or delete as
a unit. By default that is one per product: `claude-code`, `codex`,
`chatgpt`. Two personas in one product are two ids.

**Projects** divide an agent further. The first folder inside
`conversations/` or `memory/` is the project; files directly inside have
none:

```text
claude-code/
  conversations/garden-planner/0b7e….jsonl
  memory/garden-planner/watering.md
```

Use the folder `_` for "no project" when the files have folders of their own
(`memory/_/summaries/june.md`).

A coding agent keeps separate memory per repository, so this keeps
"what it knows about repository X" answerable without making a new agent for
every repository. Git worktrees count as their main repository. If a project
deserves its own sharing or deletion, `agents split` turns it into an agent.

**Subagents** are not agents. Their transcripts belong to the session that
started them.

## Conversations

### Formats

| Format | Files | Recognised by |
|---|---|---|
| `claude-code` | `<session>.jsonl`, `<session>/subagents/*.jsonl` and the `.meta.json` next to each | `sessionId` and `uuid` on message lines |
| `codex` | `rollout-*.jsonl` | a first line of type `session_meta` |
| `simple` | `.jsonl`, one message per line | `author` and `text` on every line |

A file in no known format is stored and listed as unread. It is not an error,
and a later parser picks it up.

[ATIF](https://atif.harborframework.com/spec/v2.0.md) (Agent Trajectory
Interchange Format, v2.0 final on 2026-12-18) is the open format for agent
runs. MirrorSelf will read it and export to it, instead of defining a rival.
Bundles exist because ATIF has no place for three things needed here: memory
with its history, one agent's identity across sessions, and whether a person
wrote a message.

`simple` is for everything else, including a chat you copied by hand:

```json
{"author": "human", "text": "Two days in Kyoto, no early mornings.", "time": "2026-12-20T20:14:00+08:00"}
{"author": "agent", "text": "Then start each day at ten…"}
```

`author` and `text` are required. `time`, `id`, `model` and `session` are
optional; without `session`, one file is one conversation. This format is
checked strictly: a line with an unknown key or author leaves the file
unread, and `agents show` names the line.

### Who wrote it

Every message gets an `author`:

| Author | Meaning |
|---|---|
| `human` | You typed it |
| `agent` | The agent's own words and its tool calls |
| `peer` | Another agent, including a parent instructing its subagent |
| `tool` | Output of a tool |
| `harness` | Text the product inserted: reminders, notifications, system prompts |
| `unknown` | The file does not say |

A transcript's `user` role is not this. In one developer's Claude Code
history, 177 of 551 user-role text blocks were marked as typed by a person;
the rest came from the harness or from other agents. Counting the others as
yours would put words in your mouth.

Rules:

- `human` needs a positive marker in the file. Without one the author is
  `unknown`, never a guess.
- Harness text inside a human message is split out. In the same history, 39
  of the 177 had a `<system-reminder>` inside, and 26 were nothing else. Text
  you pasted stays in your message, marked `pasted`, because you sent it but
  may not have written it.

| | `human` when | `peer` when | `harness` when |
|---|---|---|---|
| Claude Code | `turnOrigin` or `origin.kind` is `human` | `origin.kind` is `peer` or `coordinator`, or the first message of a subagent file | `isMeta`, or any other `turnOrigin` / `origin.kind` |
| Codex | it matches a `UserMessage` item (older files: a `user_message` event) | the same, in a thread another agent started | other user-role messages, and the `developer` role |

## Memory

Any text file under `memory/` is one memory entry, identified by agent,
project and path. Markdown front matter gives its title, and its modified
time if stated. If a product only shows its memory on a settings page, paste
it into one `.md` file.

`CLAUDE.md`, `AGENTS.md` and `GEMINI.md` are kind `instructions` (written for
the agent). Everything else is kind `memory` (written by the agent).

Memory changes without notice, so every import is a snapshot and the history
comes from comparing them:

- New text at a known path is a new revision. The old one is kept.
- An entry missing from a snapshot with `memory.complete = true` was
  forgotten by the agent, and is marked with the date. It applies to the
  projects that have a folder in that bundle.
- An entry missing from any other snapshot means nothing.

The history records when MirrorSelf *saw* each version, not when the agent
wrote it, unless the file says so itself.

**Conversations never disappear by absence.** Products delete old
transcripts; your copy stays until you delete it.

## In the vault

The zip itself is not kept. Every file inside is, byte for byte, as its own
raw object (kind `agent_file`), plus one small `agent_bundle` object per
agent and import that lists them:

```json
{
  "format": 1,
  "agent": {"id": "claude-code", "app": "claude-code", "name": "Claude Code"},
  "taken_at": "2027-01-02T10:00:00+08:00",
  "memory_complete": [null, "garden-planner"],
  "files": [
    {
      "path": "conversations/garden-planner/0b7e….jsonl",
      "bytes": 48252658,
      "sha256": "…",
      "chunks": ["<raw id>", "<raw id>"]
    }
  ]
}
```

`memory_complete` names the projects whose memory was copied whole; `null` is
memory without a project. This shape follows from how the vault works:

- **The agent's name is in the list, not in the file's label.** The vault
  stores identical bytes once, under the first label they arrived with. Two
  agents with the same memory file would otherwise lose one owner.
- **Chunks.** Transcripts grow by appending, and a single one can reach
  tens of megabytes. When a file starts with exactly the bytes already
  stored (checked with `bytes` and `sha256`), only the new tail is stored.
  The file is its chunks joined in order. If the start changed, the file is
  stored whole.
- **No change, no object.** An import that matches the previous list writes
  nothing.

## In the index

Derived tables, rebuilt from the vault like everything else:

| Table | One row per | Main columns |
|---|---|---|
| `agents` | agent | `id`, `app`, `name`, `note`, `share` |
| `agent_sessions` | conversation | `agent_id`, `project`, `native_id`, `title`, `started_at`, `ended_at`, `tz_offset`, `local_date`, `parent_session_id`, `parent_call_id`, `models`, `raw_id` |
| `agent_messages` | message part | `session_id`, `seq`, `native_id`, `ts`, `author`, `kind`, `text`, `chars`, `tool`, `is_error`, `pasted`, `model`, `raw_id`, `line` |
| `agent_memory` | revision | `agent_id`, `project`, `path`, `kind`, `title`, `text`, `source_updated_at`, `seen_from`, `seen_to`, `forgotten_by`, `raw_id` |

`kind` in `agent_messages` is `text`, `tool_call`, `tool_result`, `reasoning`,
`summary` (a compacted context) or `attachment` (an image or file, of which
only the presence is indexed).

- **Text is kept in full for people, agents and memory. Tool input and
  output are cut to 2,000 characters**, with the full size in `chars` and the
  original reachable through `raw_id` and `line`. In the history measured
  above, what people and agents said was about 1 MB of 318 MB.
- **Ids are deterministic:** a session is `stable_id("ases", [agent, native
  id])`, a message `stable_id("amsg", [session, native message id or line,
  part])`. The same message in two snapshots is one row.
- **Only what changed is read again.** When a transcript grows, that file is
  re-read and the rest is left alone.
- **Secrets.** Transcripts contain keys that tools printed. Strings matching
  known key formats are replaced with `[secret removed]` in the index. This
  catches common formats, not everything: a password has no format to
  recognise. The original in the vault is unchanged.

## Managing each agent

```text
mirrorself agents list                       conversations, memory entries, size, last import, sharing
mirrorself agents show <id> [--project P]
mirrorself agents memory <id> [--project P] [--history]
mirrorself agents session <session id> [--all]
mirrorself agents share <id> none|memory|all
mirrorself agents split <id> --project P --to <new id>
mirrorself agents export <id> --out F.zip
mirrorself agents delete <id>
mirrorself agents restore <id>
```

`--project` also takes the end of a name: `garden-planner` finds
`Projects-garden-planner`.

- **Share** decides what other agents can read through MCP and REST. It
  starts at `none`: what you told one agent is not for the next one until
  you say so. You always see everything in the CLI's `agents` commands.
- **Split** records that a project belongs to a new agent. Nothing is copied,
  and it works after the product has deleted its own copies. Later imports
  follow the split. The new agent starts unshared.
- **Export** writes a bundle, so it can be imported again or kept as a
  backup. It is not encrypted, and it holds the originals, secrets included.
  Importing an unchanged export stores no new files.
- **Delete** removes the agent's files from its lists, then every
  `agent_file` no list names any more. It is permanent, so it asks first. The
  id is remembered as deleted: every import of it is refused, scheduled or by
  hand, until `restore`. Restoring brings nothing back; it only allows new
  imports.

Share, split, delete and restore decisions are ops, stored in the vault and
replayed on rebuild.

### What agents see

- `v_agents`, `v_agent_sessions`, `v_agent_messages` and `v_agent_memory`
  hold only what `share` allows. Like `v_documents` they carry no text
  columns, except a conversation's title.
- Text comes from two typed tools, `get_agent_session` and
  `get_agent_memory`, wrapped by `query::untrusted`. Memory is mostly
  instructions ("always do X"), which makes it the likeliest text in the
  vault to steer another agent by accident or on purpose.
- Shared sessions join the timeline and search. Unshared ones are left out
  of both.
- `GET /v1/raw/{id}` refuses agents' files, shared or not: an original still
  holds the secrets the index leaves out. `mirrorself raw get` on this
  computer returns them.

**Limit:** sharing is one switch per agent, the same for every reader. "Codex
may read Claude Code's memory, ChatGPT may not" needs readers that prove who
they are, and today an MCP client only states its name. That comes with
grants in M4.

## What an import reads

`import agent --app …` reads a fixed list and nothing else, so settings and
credentials stay out:

| App | Conversations | Memory |
|---|---|---|
| `claude-code` | `~/.claude/projects/*/*.jsonl`, and the `.jsonl` and `.meta.json` files in `*/*/subagents/` | `~/.claude/projects/*/memory/**`, `~/.claude/CLAUDE.md` |
| `codex` | `~/.codex/sessions/**/*.jsonl`, `~/.codex/archived_sessions/**/*.jsonl` | `~/.codex/memories/**/*.md`, `~/.codex/AGENTS.md` |

`CLAUDE_CONFIG_DIR` and `CODEX_HOME` are respected, and a path after
`--app` reads another folder. `--id` stores it under another agent id, such
as `codex-work` for a second account.

Memory is read whole, so these bundles say `memory.complete = true`. Claude
Code's project comes from the folder name, Codex's from the session's working
directory, both shortened to the part below your home folder
(`Projects-garden-planner`). Codex memory has no project. Products may clean
up old transcripts, so run this on a schedule.

Work transcripts can hold your employer's code and colleagues' names. Check
that a personal copy is allowed where you work, as for the Feishu calendar.

## Not built yet

- **ATIF** reading, and export to it. Our `author` would go under
  `extensions["urn:mirrorself:agent-traces:1"]`.
- **ChatGPT and Claude.ai exports.** These wait for a real export of each.
  Public descriptions disagree on file names, and none of those checked
  mentions a memory file. Until then their zips are stored as plain files.
- **Grants per reader** (see the limit above).

## Known limits

- A file you also uploaded on its own, byte for byte the same as one in a
  bundle, is one object in the vault under whichever label came first. If the
  bundle came first, deleting the agent deletes that object.
- Deleting removes the data from this vault. Backups, exports and other
  copies of the vault keep theirs. If such a copy brings the objects back,
  the index still ignores them, and deleting again removes them.
- A subagent that Claude Code's file does not link to a call is shown under
  its session.
- An export holds the newest version of every transcript and the memory the
  agent has now. Earlier revisions and forgotten entries stay in the vault.

## Where it is in the code

`crates/core/src/agents/`: `files` reads bundles and installed agents,
`store` writes to the vault and deletes from it, `parse/` has one parser per
format, `index` builds the tables, `decisions` replays share, split, delete
and restore, and `query` reads it all back. Tests with exact rows are in
`crates/core/tests/agents.rs`, over `fixtures/agents/` and the two example
bundles.
