# Extension plan: agents that file, formats that grow

Status: agreed on 2027-01-01; the three workstreams, the web console and the
integration pass are merged. `crates/cli/tests/teaching.rs` runs the whole flow
on synthetic data; the 20-screenshot test below has not been done.
`docs/demo-plan.md` still holds for everything it describes
(sources, raw kinds, the `items` envelope, recipes).

## Goal

MirrorSelf is a connector, a store, an analysis and retrieval engine, and a
presentation layer for a person's own data. It does not insist on its own
agent, UI or storage. This iteration closes the gap between that and what
exists, which reads health reports well and files little else:

1. Drop in a screenshot of anything, and its text can be found.
2. Any kind of record can have a format with typed fields, defined by a data
   file, with presets to start from.
3. The user's own agent proposes how to file an item, a new format, or a
   source to sync. Nothing it proposes takes effect until the user approves.

The test for the whole: file 20 screenshots and teach two sources without
touching Rust, and both still sync a month later.

## Paused

- New lab-layout rules (`models/rules.rs`). Fix a wrong value; do not add
  support for another layout.
- ~~The macOS app (PR 4).~~ Resumed on 2027-01-02: `docs/apps-plan.md`.

## Rules for every workstream

- Work on your own branch and commit there. Do not push, open a pull request
  or merge; the integration pass does that.
- Edit the files you own. Where a shared file needs a line, keep the change
  small and local. Do not reformat or reorder it.
- **Never open a real home with a workstream build** (`~/.mirrorself`,
  `~/.mirrorself-demo`): migrations are forward-only and the reserved numbers
  are not final until integration. Always set `MIRRORSELF_HOME` or `--home`
  to a throwaway directory.
- Fixtures are synthetic, with made-up names and values.
- Deleting the index and rebuilding must give identical rows.
- `cargo clippy --all-targets -- -D warnings` and `cargo test` must pass.

## Ownership

| | Text | Formats | Proposals |
|---|---|---|---|
| Migration | `0009_file_text.sql` | `0010_collections.sql` | `0011_proposals.sql` |
| Core | `pipeline/report.rs`, `pipeline/files.rs`, `importers/files.rs`, `enrich/review.rs`, `pipeline/link.rs` | `collections.rs` (may become a folder), `labs.rs`, `labs/packs.rs`, `sync/generic.rs`, `sync/recipe.rs` (`ItemRules` only) | `proposals.rs` (may become a folder), `config.rs`, recipe loading in `sync/` |
| Surfaces | the `search_records` entry in `tools.rs`; search and items in `query.rs` | `schema` command in `main.rs`; `schema_doc` in `query.rs` | `tools.rs`, `mcp.rs`, `cmd_agent.rs`, a new CLI command |
| Docs | README "Checkup reports" and "Not yet" where they change | README "Schema packs", `examples/schema/` | README "Connect an agent", `docs/proposals.md` |

`lib.rs`, `sources.rs` (`SOURCES`) and `db.rs` (`MIGRATIONS`) are already
prepared: each workstream's module, source and migration are registered as
stubs. Fill them in; do not touch the registrations.

## Contracts

### Text

- Text read by OCR from an uploaded image or scan belongs to its item: it
  shows in `v_items.text` and in search, whether or not the file turned out
  to be a report.
- Per field the order is: user edit, rule value, OCR text, confirmed model
  value. Which one is shown is visible in an added column.
- An item nobody has classified stays `needs_review`, so an agent can ask for
  exactly those. A file recognised as a report is classified, so its item no
  longer waits for review.
- It is untrusted document text, like any other item text.

### Formats

- A pack (`<home>/schema/*.toml`, `format = 1`) may hold `[[collection]]`
  tables next to `[[analyte]]`, or only one of the two. Unknown keys stay an
  error, and a pack stays data: no expressions, no code.
- A collection has an `id` (`receipt`), display names, a category, typed
  fields, and names the fields that are its key, time and title.
- The dictionary built from the packs (`labs::Dictionary`) also carries their
  collections, because every context already gets it. The signature that
  re-runs lab extraction covers analytes only: adding a receipt format must
  not read every report again.
- A record comes from one of two places: a sync recipe that maps response
  fields to a collection, or an item filed by decision
  (`collections::file_item`, raw kind `item_filing`).
- Each collection is readable as its own view, `v_c_<id>`, with one typed
  column per field, and all of them through `v_records`. `run_sql` and
  `mirrorself://schema` pick them up like every other `v_*` view.

Two functions are fixed so that proposals can call them before they exist:

```rust
collections::check_filing(dict, collection, values) -> Result<()>
collections::file_item(app, item_id, collection, values, actor) -> Result<Value>
```

### Proposals

- A proposal is a raw object (`agent_proposal`); the user's decision on it is
  another (`proposal_decision`). Both survive deleting the index.
- Kinds: `filing` (type, subtype, title, date, place for an item, and
  optionally a collection with values), `format` (the text of a pack) and
  `source` (one `[[sync]]` recipe).
- A proposal is checked when it is made, with the code that checks the real
  thing: `enrich::review::Edit`, `labs::packs::check_candidate`,
  `collections::check_filing`, `sync::Recipe`. It is checked again when it is
  approved, since the home may have changed.
- Approval applies exactly what was shown. For a source that means the whole
  command or URL, its arguments and the names of the secrets it uses. A
  proposal never holds a secret's value.
- An approved format is written to `<home>/schema/<pack name>.toml`, an
  approved source to `<home>/recipes/<recipe name>.toml`. Recipes there load
  like those in `mirrorself.toml`, which MirrorSelf does not rewrite.
- Agents can propose and can see what became of their proposals. Approving is
  a command for the user, never a tool.

## Integration

The branches are merged in the order text, formats, proposals, and then
checked together: a screenshot is found by its text, an agent proposes the
receipt format and files the screenshot in it, a second agent proposes a
source that fills a collection, and a rebuild leaves every row as it was.
