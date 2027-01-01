# Proposals

An agent can suggest three kinds of change: how to file an item, a data
format, and a source to sync. It cannot make any of them. A suggestion is
stored as a proposal, you see everything it would change, and it takes effect
only when you approve it.

```bash
mirrorself proposals list
```

```bash
mirrorself proposals approve
```

`approve` without an id goes through what waits for you, oldest first: it
prints each proposal in full and asks. Anything but `y` or `yes` leaves it
waiting.

| Command | Purpose |
|---|---|
| `mirrorself proposals list [--all]` | What waits for you; with `--all` also what you decided |
| `mirrorself proposals show <id>` | Everything one would change, and its code |
| `mirrorself proposals approve [<id>…]` | Show, ask, apply. Needs a terminal |
| `mirrorself proposals approve <id> --code <code>` | Apply what `show` printed, without being asked |
| `mirrorself proposals reject <id> [--reason TEXT]` | Turn it down. The agent can read the reason |

All of them accept `--json`.

## What protects you, and what does not

The approval view is the protection. An agent reads files, and a file can hold
text that tells it to propose something harmful. So:

- **Everything is shown.** For an item, each field before and after. For a
  format, the whole file. For a source, the program or the server's host,
  every argument, environment variable and header, the schedule, the names of
  the secrets it gets and whether they are stored, and the whole file. When a
  file would be replaced, its lines are marked `-` (goes) and `+` (comes).
- **Text cannot disguise itself.** Control characters, characters that reverse
  or hide text, and line breaks inside a value are printed as `\u{…}`. Values
  are in quotes and lines of a file stand behind a margin, so none of them can
  pass for a line that MirrorSelf wrote.
- **You approve what you saw.** The code is a digest of the proposal and of
  what it would change: the item's present values, or the file's present and
  new text. If any of that is different when you approve, the code no longer
  fits and nothing happens.
- **Nothing runs early.** MirrorSelf never starts a proposed program or calls
  a proposed server before you approve, not even to test it. Approving does
  not run it either; the next sync does.

What this does not do:

- **It does not confine an agent that has a shell.** Such an agent can run any
  `mirrorself` command, `proposals approve` included, and can edit the files
  in your home directly. The guide tells it not to, and nothing enforces that.
  Approval protects you where the agent is limited to the MCP server, or to
  the `mirrorself agent` commands.
- **It does not vouch for a program.** You approve the program's name or path
  and its arguments, not what is inside it. A script can change after you
  approved the recipe that runs it. Approve a source only if you know the
  program, and take special care with `sh`, `python`, `npx` and others that
  run what their arguments name; the view points those out.
- **It does not check a claim.** Who proposed something is the name the agent
  gave itself. An MCP server's read-only mark is that server's own word.
- **It does not find every secret.** Credentials of a well-known shape or
  under a telling name are refused. One that is hidden well enough is not.
  Proposals are kept in the encrypted vault like everything else.

## For agents

Four tools, the same over MCP and `mirrorself agent call`. All are audited.
REST has none of them.

| Tool | Scope | Arguments |
|---|---|---|
| `propose_filing` | `proposals:write` | `item_id`, `reason`; any of `type`, `subtype`, `title`, `date`, `place`; `collection` with `values` |
| `propose_format` | `proposals:write` | `pack` (the whole TOML file), `reason` |
| `propose_source` | `proposals:write` | `recipe` (the keys of a [`[[sync]]` table](sync.md#recipe-reference), as JSON), `reason` |
| `list_proposals` | `proposals:read` | `state`, `id` (also returns the content), `limit` |

The proposing tools are marked `readOnlyHint: false`, because they store
something, and `destructiveHint: false`. `mirrorself agent tools <name>`
prints the full input schema.

- A proposal is checked at once with the code that checks the real thing. A
  refusal says what to fix, and nothing is stored.
- The same content again, while it waits, is the same proposal (`created` is
  `false`).
- If you rejected the same content before, the answer says so and repeats
  your reason. The agent may propose it again; you are told as well.
- At most 100 proposals may wait. A reason holds up to 500 characters, a pack
  64 KiB, a recipe 16 KiB, and a record's values 64 KiB.
- The code is never given to an agent through these tools.

A source, as an agent with a shell proposes it:

```bash
mirrorself agent call propose_source --client codex - <<'JSON'
{
  "reason": "You asked to keep your open issues next to your calendar",
  "recipe": {
    "name": "open-issues", "adapter": "cli", "source": "github", "kind": "cli_response", "interval": "1h",
    "cli": { "program": "gh", "args": ["issue", "list", "--repo", "example/app", "--json", "number,title,createdAt"] },
    "items": { "key_field": "number", "title_field": "title", "time_field": "createdAt", "subtype": "github_issue" }
  }
}
JSON
```

### What a source may not do

Every recipe is checked as `mirrorself.toml` is (see
[Scheduled sync](sync.md)). A proposed one is also refused when its program is
a path relative to some directory, when its URL carries a user name or
password, when an argument looks like a credential, and when its name is taken
by a recipe in another file.

## What approving does

| Kind | Effect |
|---|---|
| Filing | Your own review decision on the item, as `mirrorself items edit` makes it, which also marks the item confirmed. With a `collection`, the record is filed there first. |
| Format | `<home>/schema/<pack name>.toml` |
| Source | `<home>/recipes/<recipe name>.toml` |

Files are written whole or not at all. The home is then read back, and if it
does not load, or if the approval cannot be recorded, the file is put back as
it was and the proposal keeps waiting. One case is not undone: a filing that
both adds a record and changes the item is two decisions, and if the second
cannot be stored the first remains. The error says so, and approving again
completes it.

### When it takes effect

| | A format | A source |
|---|---|---|
| The next `mirrorself` command | yes | yes |
| A running `mirrorself sync daemon` | when it next processes data | within a minute, without a restart |
| A running `mirrorself serve` or agent connection | when it next processes data; restart it to switch at once | it runs no syncs |

To take something back, delete the file, or edit the item again. Deleting a
recipe stops it; what it fetched stays.

## How it is stored

A proposal is a raw object of kind `agent_proposal`, and your decision one of
kind `proposal_decision`. Both are in the vault, so they survive deleting the
index. Their processors only copy them into tables, which `v_proposals` joins:

| Column | Meaning |
|---|---|
| `id`, `kind`, `target` | `prop_…`; `filing`, `format` or `source`; the item, pack or recipe |
| `state` | `pending`, `approved` or `rejected` |
| `reason`, `agent`, `surface`, `proposed_at` | Why, who (by its own account), over what (`mcp-stdio`, `cli-agent`), when |
| `decided_at`, `decision_reason`, `applied` | Your decision, and what approving it changed |
| `content`, `raw_id` | What was proposed, as JSON, and the raw object that holds it |

A rebuild brings back these rows and never applies a proposal again. If you
delete an approved recipe and rebuild, it stays deleted. No sync recipe may
store its responses as one of these kinds, so nothing a source returns can
count as your decision.
