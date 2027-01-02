# MirrorSelf

A user-owned personal data layer. MirrorSelf keeps every original file in an
encrypted vault, derives a linked, queryable index from it, and lets you and
the agents you choose (Claude, ChatGPT, local coding agents) ask questions
through a CLI, a REST API and MCP.

This build covers milestones **M0 (foundations)**, **M1 (server, Apple
Health, CLI, local MCP)** and **M2 (checkup reports)** from *MirrorSelf —
System Architecture v1*, plus the multi-source demo described in
[docs/demo-plan.md](docs/demo-plan.md). It runs as a personal server
(deployment mode B) on macOS or Linux.

## What works

- **Encrypted raw vault.** Each file gets its own AES-256-GCM key, wrapped by
  your vault key. Files are addressed by HMAC-SHA256, so importing the same
  file twice stores it once. Storage is local disk or NAS (`local:/path`).
- **Encrypted index.** SQLCipher, keyed from the vault key. Delete it at any
  time and run `mirrorself process --rebuild` to get identical results back.
- **Apple Health import.** `export.zip` or `export.xml`, streamed. Units are
  normalized to UCUM, timestamps are stored as UTC plus the original offset,
  and a watch's and a phone's overlapping samples count once.
- **Alipay bills.** The CSV that Alipay emails becomes exact transactions
  and a daily spend metric ([docs/sources/alipay.md](docs/sources/alipay.md)).
- **Feishu calendar.** `lark-cli` output becomes meetings, the people and
  rooms in them, and daily meeting time
  ([docs/sources/feishu.md](docs/sources/feishu.md)).
- **Files.** PDFs, text, Markdown and photos become items with a title,
  extracted text, time and location where the file carries them. Where OCR
  exists, the text in any screenshot, photo or scan is read too, so a
  takeaway order or a train ticket is found by its words. A vision-capable
  model is optional; its answers wait for your review
  ([docs/model.md](docs/model.md)).
- **Scheduled sync.** Saved recipes pull from MCP servers and command-line
  tools on a schedule, read-only tools only, and store every response in the
  vault; a GitHub recipe is included ([docs/sync.md](docs/sync.md)).
- **Phone upload.** A page for sending files from a phone on the same
  network, paired with a one-time code ([docs/upload.md](docs/upload.md)).
- **Web console.** The same home in a browser: overview, timeline, metric
  charts with baselines, money, labs, the review queue, files, search and the
  audit log ([docs/apps.md](docs/apps.md)).
- **Apps.** The same sections in an app for the iPhone, iPad and Mac
  ([apps/apple](apps/apple/README.md)) and for Android
  ([apps/android](apps/android/README.md)). You build them yourself; they
  sign in to your home and keep no copy of its data.
- **Sign in with Google.** Your home asks Google itself, and lets in only the
  addresses you list ([docs/google-sign-in.md](docs/google-sign-in.md)).
- **Derived data.** Daily aggregates, 28-day personal baselines and z-scores,
  sleep sessions, workouts, notable deviations on a timeline, device and
  activity entities with links, and full-text search.
- **Provenance.** Every value carries `raw_id`, `run_id` and confidence.
  `processor_runs` records every processor version that ran.
- **Checkup reports.** `mirrorself import report` takes PDFs, photos and
  phone screenshots (zh and en); a PDF or an image sent through the upload
  page or `import auto` is read too, and filed as a report when its content
  shows one. Values become lab rows with LOINC codes,
  UCUM units, the report's own printed range and flag, the panel they sit
  under, confidence, and the page and box they were read from. Anything
  uncertain waits in a review queue; review decisions are user ops kept in
  the vault, so they survive a deleted index. A screenshot of an imaging
  viewer becomes an imaging study on the day its overlay names.
- **Schema packs.** A TOML file in `<home>/schema/` teaches the engine lab
  analytes it does not know (names as printed, a LOINC or local code, units
  and conversion factors), and kinds of record of your own (receipts,
  tickets, books) with typed fields, without a rebuild; see
  [Schema packs](#schema-packs).
- **One query layer, three surfaces.** The CLI (`--json` on every read), REST
  (`/v1`, bearer token, loopback only) and MCP over stdio (16 tools, the
  `mirrorself://schema` resource and 2 prompts). An agent can use the same 16
  tools through the CLI instead of MCP (`mirrorself agent`). Every agent and
  API call is written to the audit log.
- **Agents propose, you decide.** An agent can suggest how to file an item, a
  data format or a source to sync. You see exactly what would change, and
  nothing takes effect before you approve it; see
  [Let an agent propose changes](#let-an-agent-propose-changes).

## Quick start

```bash
cargo build --release
```

```bash
./target/release/mirrorself init
```

```bash
./target/release/mirrorself import apple-health ~/Downloads/export.zip
```

```bash
./target/release/mirrorself overview
```

```bash
./target/release/mirrorself metrics ms:resting_hr --from 90d
```

Checkup reports (PDF, JPEG, PNG or HEIC; `--lang` is a hint for OCR):

```bash
./target/release/mirrorself import report ~/Documents/checkup-2025.pdf --lang zh
```

```bash
./target/release/mirrorself review list
```

```bash
./target/release/mirrorself labs --analyte LDL-C --compare
```

Other files go in the same way. Name the source, or let it be detected:

```bash
./target/release/mirrorself import alipay ~/Downloads/alipay_record.csv
```

```bash
./target/release/mirrorself import auto ~/Downloads/checkup.pdf
```

Meeting time next to sleep, one row per day, through the same SQL surface
agents use:

```bash
./target/release/mirrorself sql "SELECT m.date, m.value AS meeting_min, s.value AS sleep_min FROM v_metrics_daily m JOIN v_metrics_daily s ON s.date = m.date AND s.code = 'ms:sleep_asleep_total' AND s.stat = 'sum' WHERE m.code = 'ms:meeting_minutes' AND m.stat = 'sum' ORDER BY m.date"
```

To try it without real data, generate a synthetic export (fake, deterministic):

```bash
./target/release/mirrorself dev synth-apple-health --years 5 --out /tmp/synthetic-export.zip
```

Back up `~/.mirrorself/vault.key`. Without it the vault and index cannot be
decrypted. Set `MIRRORSELF_HOME` or pass `--home` to use another directory.

## See it: the web console

`mirrorself serve` also serves a web console at <http://127.0.0.1:12500/>.
Sign in with the token in `~/.mirrorself/api.token`
(`pbcopy < ~/.mirrorself/api.token`), or with your Google account once
[that is set up](docs/google-sign-in.md). It reads through the REST API, so its
reads appear in the audit log. See [docs/apps.md](docs/apps.md).

To open it from anywhere, put a tunnel and a sign-in in front of it on the
same machine: [docs/public-access.md](docs/public-access.md), with service
files for a Linux server in `deploy/vps/`.

## Connect an agent

An agent connects through MCP or through the command line. Both give it the
same 16 tools, the same results and the same audit log. Of the tools, 13 only
read and 3 propose changes that wait for you.

| | MCP | Command line |
| --- | --- | --- |
| Works with | Any MCP client, including chat apps without a shell | Any agent that can run commands |
| Setup | Register a server | Save a guide where the agent looks for instructions |
| What the agent can reach | Only the 16 tools | Whatever its shell can: see [Limits](#limits-of-the-command-line) |

### MCP

Claude Code:

```bash
claude mcp add mirrorself -- /absolute/path/to/mirrorself mcp serve --stdio
```

Claude Desktop (`claude_desktop_config.json`):

```json
{ "mcpServers": { "mirrorself": { "command": "/absolute/path/to/mirrorself", "args": ["mcp", "serve", "--stdio"] } } }
```

Then ask: *"How did my resting heart rate change over the last 90 days?"* The
answer comes from `get_metric_series`, which returns the record ids behind
each day.

### Command line

`mirrorself agent guide` prints what an MCP client learns when it connects:
what MirrorSelf holds, the tools, and how to call them. Save it where your
agent looks for instructions.

Claude Code, as a skill it loads when a question needs it:

```bash
mkdir -p ~/.claude/skills/mirrorself && /absolute/path/to/mirrorself agent guide --skill > ~/.claude/skills/mirrorself/SKILL.md
```

Codex, or any agent that reads an `AGENTS.md`:

```bash
/absolute/path/to/mirrorself agent guide >> ~/.codex/AGENTS.md
```

The guide holds the path of the binary that printed it, and the home if you
chose one with `--home` or `MIRRORSELF_HOME`. Print it again after you move
either one or upgrade, and replace the old text.

| Command | Purpose |
| --- | --- |
| `mirrorself agent guide [--skill]` | Instructions for the agent, as Markdown |
| `mirrorself agent tools [name]` | The tools and their input schemas, as JSON |
| `mirrorself agent call <tool> [arguments]` | Run a tool. Arguments are a JSON object, or `-` for stdin |
| `mirrorself agent schema` | The views `run_sql` can read, and the metric and lab codes |

```bash
mirrorself agent call get_metric_series --client codex '{"metric": "ms:resting_hr", "from": "90d"}'
```

The result is JSON on stdout. A failed call prints its reason on stderr and
exits with 2 (bad arguments), 3 (no home), 4 (not found), 5 (in conflict with
what is already there), 6 (not permitted) or 1 (anything else). `--client`, or the `MIRRORSELF_CLIENT` variable, is the
name that `mirrorself audit` shows; the agent states it itself, so it is a
label and not proof of who called.

#### Limits of the command line

- It is a convenience, not a boundary. An agent with a shell runs as you: it
  can also run the other `mirrorself` commands, which are not logged as agent
  access, and read the files in your home, `vault.key` included. That covers
  `mirrorself proposals approve`: it could approve its own proposal. The guide
  tells it to use only `agent` commands, but nothing enforces that. To confine
  an agent to the 16 tools, connect it through MCP and give it no shell.
- The agent needs write access to the MirrorSelf home, because every call is
  logged. In a sandbox that forbids it, calls fail and return nothing.

### Let an agent propose changes

Ask an agent to sort the files nobody has classified, to set up a format for
your receipts, or to fetch something on a schedule. It proposes, and the
proposal waits for you:

```bash
mirrorself proposals approve
```

This prints each waiting proposal in full and asks: the item before and after,
the whole format, or the source's command or URL with every argument, its
schedule and the secrets it needs. Nothing takes effect before you say yes, and
a proposed source is never run before that, not even to test it.

| Command | Purpose |
| --- | --- |
| `mirrorself proposals list [--all]` | What waits for you; `--all` adds what you decided |
| `mirrorself proposals show <id>` | Everything one would change, and the code that approves it |
| `mirrorself proposals approve [<id>…] [--code CODE]` | Apply it. Asks at a terminal; anywhere else it needs the code |
| `mirrorself proposals reject <id> [--reason TEXT]` | Turn it down. The agent can read why |

Approval protects you only where the agent is limited to the MCP server or to
`mirrorself agent`. An agent with a shell can run any `mirrorself` command,
this one included. Read a proposed source with care: an agent may have been
talked into it by a file it read. [docs/proposals.md](docs/proposals.md) has
the details.

## REST API

`mirrorself serve` listens on `127.0.0.1:12500` (MirrorSelf's reserved port
block is 12500–12599) and exits if the port is taken. Send the token from
`~/.mirrorself/api.token` as `Authorization: Bearer …`.

| Method and path | Purpose |
| --- | --- |
| `GET /v1/health` | Liveness, no auth |
| `GET /v1/overview` | Coverage, sources, latest key values |
| `GET /v1/timeline?from&to&types&limit&offset` | Events and notable deviations |
| `GET /v1/metrics` | Metric codes |
| `GET /v1/metrics/{code}/series?from&to&bucket&stat` | Series with baseline and z |
| `GET /v1/metrics/{code}/compare?a_from&a_to&b_from&b_to` | Two periods compared |
| `GET /v1/labs?code&from&to` | Lab results with values, ranges and flags as printed, and source pages |
| `GET /v1/labs/compare?code` | Checkup comparison: an analyte across reports |
| `GET /v1/documents` · `GET /v1/documents/{id}?include_text` | Documents; text is returned as untrusted data |
| `GET /v1/review?all&document` | Extracted values waiting for review |
| `POST /v1/review/{id}` | `{"action": "confirm"}`, `{"action": "edit", "value": 3.5, "unit": "mmol/L", …}` or `{"action": "reject"}` |
| `GET /v1/entities?q` · `GET /v1/entities/{id}/links` | Entities and linked records |
| `GET /v1/search?q&from&to&kinds` | Search (substring match for Chinese, Japanese and Korean) |
| `GET /v1/transactions?from&to&direction&counterparty&counted_only` | Transactions with exact totals |
| `GET /v1/items?from&to&types&status&located_only&include_text` | Files and generic records with metadata |
| `POST /v1/upload?name=…` | Store one file (raw request body); see docs/upload.md |
| `GET /upload` | The phone upload page |
| `GET /` | The web console (static; signs in with Google or the API token) |
| `GET /v1/auth/config` · `GET /auth/google/start` · `POST /v1/auth/token` | Google sign-in, no auth; see docs/google-sign-in.md |
| `GET /v1/auth/session` · `GET /v1/auth/sessions` · `DELETE /v1/auth/sessions/{id}` · `POST /v1/auth/sign-out` | Who is signed in; ending sessions |
| `POST /v1/query/sql` | Read-only SQL over `v_*` views |
| `GET /v1/audit` | Access log |
| `GET /v1/raw/{id}` | The original file |

Dates accept `YYYY-MM-DD`, `today`, or look-backs such as `90d`, `12w`, `6m`, `1y`.

## Checkup reports (M2)

1. **Ingest.** The original file goes into the encrypted vault like any other
   raw object; importing it again stores nothing new.
2. **OCR** (`report.ocr`), behind the `ModelProvider` trait. On macOS the
   `apple-vision` provider reads PDF text layers with PDFKit and scans and
   photos with Apple Vision (Chinese and English), through a small Swift
   helper (`crates/core/swift/`) that MirrorSelf compiles on first use. Each
   image is read twice, the second time English-only, and a number counts as
   confirmed when both readings agree. Elsewhere, set `[ocr] provider` in
   `mirrorself.toml` (`recorded:<dir>` replays saved OCR; `none` stores the
   file and reports that it cannot be read yet).
3. **Extraction** (`report.extract`) fills the lab schema from §5 of the
   architecture (analyte, LOINC, value, unit, printed range and flag, page,
   box, confidence) with a deterministic layout parser. A provider with an
   LLM can override this step and return the same schema.
4. **Review.** A value goes to the queue when its confidence is below 0.9
   (`[pipeline] review_confidence`), its unit does not fit the analyte, it is
   physiologically implausible, its printed flag contradicts its printed
   range, or its analyte is not in the dictionary (the built-in analytes
   plus your [schema packs](#schema-packs)). Queued values stay out of
   `v_labs` and agent results until you confirm, edit or reject them.

A value is stored as a number and as the report prints it: `value` 4.2 comes
with `value_as_printed` `"4.20"` in `/v1/labs`, `/v1/labs/compare`,
`/v1/review`, the agent tools and `v_labs`, and the command line prints it.
It is the value alone, without the flag or unit attached to it, and it keeps
a decimal comma (`5,20`) or a thousands separator (`1,200`) the report
prints. To show a lab value, use `value_as_printed`; when it is null, show
`value` with a decimal point and no grouping, or else `value_text`. It is
null once you correct the value in review (`extracted` still says what was
read), and for reports filed by an older version until the next
`mirrorself process`, which reads the stored OCR again and keeps your
decisions.

What people have is rarely the printed report. Besides a tidy table the
extractor reads:

- **A screenshot of a clinic's app** (one panel per screen). The reference
  range comes before the value, the unit is glued to the number
  (`3.86mmol/l`), and a long name or range wraps onto a second line while the
  other cells sit beside the gap. The date under the table is the result's
  date; the clock in the status bar only marks the file as a screenshot
  (`details.capture`). When the app lists a panel without its values, no
  result is made up and nothing waits for review: the rows are recorded in
  `details.rows_without_value`.
- **A clinic's own PDF.** Ranges and flags in parentheses (`(0.00-2.30)`,
  `2.71 (H)`), a method after each range, footnote marks on names, the day
  the copy was printed in the header (never taken as the report date when
  another date is there), and stool and urine sections, whose `红细胞` and
  `白细胞` are not blood counts and stay unmapped.
- **A screenshot of an imaging viewer.** No lab rows; the document becomes an
  `imaging_study` with the overlay's date, facility and accession number, and
  an event of that type on the timeline.
- **A long screenshot.** A phone's scrolling capture of a whole report is one
  image a screen wide and many screens high. Apple Vision returns nothing
  for an image that tall, so the OCR helper reads anything more than three
  times as high as it is wide in bands two widths high. Bands overlap by a
  fifth of the width: a line cut by the edge of one band is whole in the
  next, and a line both bands read is kept once. The result is one page.
- **A comparison with an earlier visit.** Some annual reports set this
  visit's results beside the last one's (`上次（2024-03-05） 本次（2025-03-11）`
  over two pairs of result and reference columns). Only this visit's columns
  are read, by where they sit under the header. A row the report's own tables
  also show is dropped; a value only the comparison shows waits for review
  (confidence 0.8), because which column is this visit's rests on the header
  alone. The arrows in such a table say which way a value moved, so they are
  not flags. Nothing the earlier visit showed is stored: it belongs to that
  visit's own report.

`documents.doc_type` says which it was (`checkup_report` or `imaging_study`),
`v_documents.details` holds the rest (kind, capture, panels, rows without a
value, the imaging study, the schema packs it was read with),
`v_labs.panel` is the title each row sits under and `v_labs.value_as_printed`
the value's own text. All of these are text as printed, so untrusted.

**Uploads.** `import report` declares a file a report: it is read, and a
problem reading it is an error. The upload page and `import auto` cannot
know what a PDF or an image is, so the file keeps its generic kind
(`file_pdf`, `file_image`) and its file item, and the same two processors
read it as a candidate. It is filed as a document only when it shows what a
report shows: two rows that name a known analyte with a value that fits it
(the right kind of unit, a plausible size) or that are listed without a
value, or one such row printed with a reference range, or an imaging
viewer's overlay. `v_documents.details` then carries `recognised_by:
"content"` and the `evidence` counts. Anything else stays a plain file:
no document, no lab rows, no error. A nutrition label does not pass (sodium
in milligrams is not a lab unit), nor does one bare number in a chat.

What OCR read belongs to the file's item either way:

- **Text.** It is the item's text in `v_items`, `query_items` and search,
  unless you edited the text or the file has text of its own (a PDF's text
  layer). `v_items.text_source` says which one is shown: `user`, `rule`,
  `ocr` or `ai`. OCR can misread a character.
- **Status.** A file filed as a report is classified: its item has the
  document's title and type and does not wait for review. Any other image or
  scan stays `needs_review` until someone says what it is, and
  `data.reason` tells `text_not_classified` (its text was read) from
  `no_text_read` (`data.unread` says why). A camera's photo is a photo
  whatever is written in it, so it does not wait; a screenshot does, also
  when it records the time it was taken.
- **Search.** A report is one hit, its document. The item has no hit of its
  own; its file name and anything you wrote on it lead to the document.
- **Title.** Other files keep their file name as title: the largest or first
  line of a screenshot is as often a clock or a price as a name.

- The decision is derived, never stored on the raw object, so a later
  extractor version can revise it and a rebuild reproduces it.
- Candidates are read only where OCR exists. Without a provider they wait,
  and the first `process` (or upload) after one is configured reads all of
  them. `[ocr] recognise_uploads = false` turns this off, the text of
  other files included; `import report` still works.
- PDFs over 80 pages and files over 64 MiB are not tried. A candidate OCR
  cannot read is left alone (`mirrorself process` prints why), and
  `mirrorself process --rebuild` tries again.
- Reading costs time for every uploaded PDF and image, report or not. With
  Apple Vision on an M-series Mac mini: under a second for a phone
  screenshot or a small photo, about 0.7 s per scanned page, about 4 s
  for a 25-page PDF with a text layer, and about a second per band of a
  long screenshot. Full-resolution camera photos were not measured.

Why this provider: on this Mac only Apple's command-line tools are installed
(no Ollama, PaddleOCR or Tesseract), and the on-device Foundation Models LLM
reports `deviceNotEligible`. Vision reads Chinese and English well, needs no
download and keeps every byte on the machine; an opt-in cloud API would
send health data off the host (and, for users in mainland China, abroad).

Flags are always the report's own; `vs_printed_range` only compares a value
with the range printed next to it. Document text is untrusted: tools return
it inside `<untrusted-document-text>` delimiters, and remarks on a report
never become lab rows.

Accuracy on the synthetic eval set (12 reports, zh and en, each as a PDF, a
scanned PDF and phone photos: 48 documents, 729 values): 97.5% of analyte,
value and unit triples correct straight from extraction, 100% after review,
with no wrong value skipping the queue. Re-run it with
`mirrorself dev eval-reports fixtures/reports/eval`.

## Schema packs

A schema pack is a TOML file in `<home>/schema/` (by default
`~/.mirrorself/schema/`) that teaches this home something new: lab analytes
(`[[analyte]]`), kinds of record (`[[collection]]`), or both. It is a data
file, not a plugin: nothing in it runs. A few come with the binary:

```bash
./target/release/mirrorself schema presets
```

```bash
./target/release/mirrorself schema add book
```

`schema add` copies a preset (`receipt`, `ticket`, `book` or
`specialist-tests`, the commented files in [examples/schema](examples/schema))
into the home and applies it. The copy is yours to change; a file that is
already there is never overwritten. `mirrorself schema` lists the packs that
loaded and what each defines.

### Lab analytes

The built-in dictionary knows the analytes of an ordinary checkup. A
specialist panel (hormones, tumour markers, vitamins) prints names it does
not know: those rows wait in the review queue as `unmapped_analyte`, and a
screenshot that shows nothing else is not recognised as a report. An
`[[analyte]]` entry adds what is missing.
[examples/schema/specialist-tests.toml](examples/schema/specialist-tests.toml)
is a commented pack to start from.

```toml
name = "my-panel"
version = "1.0.0"

[[analyte]]
code = "2986-8"                      # LOINC, or local:<slug> when there is none
also = ["14913-8"]                   # other codes for the same analyte
display = "Testosterone"
display_zh = "睾酮"
aliases = ["睾酮", "TESTO"]           # as your reports print it
unit = "nmol/L"                      # stored in this unit next to the printed one
other_units = { "ng/dL" = 0.03467 }  # value × factor = value in `unit`
plausible = [0.05, 200]              # optional
```

| Key | Meaning |
|---|---|
| `name`, `version` | The pack's identity: lowercase letters, digits, `.`, `_`, `-` for the name; any version string. Two packs cannot share a name. |
| `format`, `description` | Optional. `format = 1` is the only format; the description is for people. |
| `code` | A LOINC code (its check digit is verified; that it is the right code is yours to check) or `local:<slug>`. |
| `also` | Other codes that mean the same analyte, for example the molar variant. |
| `display`, `display_zh` | The names shown with results. `display_zh` is optional. |
| `aliases` | Names and abbreviations as printed. Matching ignores case, spaces, punctuation and full-width forms, and allows one misread character in a long name. The display names match too. |
| `unit` | The unit results are stored in (`value_canonical`). `"{ratio}"` for a number printed without a unit. Required unless `qualitative`. |
| `other_units` | Other units a report may print, each with the factor that converts a value to `unit`. |
| `plausible` | `[low, high]` in `unit`: a value outside waits for review as a probable misread. Wide limits, not a reference range. Optional. |
| `qualitative` | `true` for results such as 阴性 or positive. No unit. |
| `specimen` | `"urine"` for an analyte that is matched only in a urinalysis section or under a name that starts with 尿 or urine. |

Then:

```bash
./target/release/mirrorself process
```

`process` extracts every report again from the OCR already stored (no OCR
runs), so rows that waited as unmapped are filed under the pack's codes, and
uploads that were plain files are looked at again. The same happens after
you edit or remove a pack that holds analytes: the names, versions and
content hashes of those packs are part of the version `report.extract`
records (`1.2.0+packs.3f2a9c1d5e6b`), and each document lists them in
`details.schema_packs`. Review decisions are kept, and a rebuild from the
vault gives the same index for the same packs.

### Kinds of record

A `[[collection]]` entry defines a kind of record with typed fields. Each
collection is a view, `v_c_<id>`, with a column per field, and its records
are on the timeline and in search.

```toml
name = "tea"
version = "1.0.0"

[[collection]]
id = "tea"                           # read as v_c_tea
display = "Tea"
display_zh = "茶"
category = "nutrition"
key = ["name", "bought_on"]          # optional: what makes two records one
time = "bought_on"                   # optional: puts it on the timeline
title = "name"                       # what a record is called

[[collection.field]]
id = "name"
type = "text"
display = "Name"
required = true

[[collection.field]]
id = "bought_on"
type = "date"
display = "Bought on"

[[collection.field]]
id = "price"
type = "money"
display = "Price"
currency = "CNY"                     # for an amount that names none
```

| Key of a collection | Meaning |
|---|---|
| `id` | 1 to 40 of `a-z`, `0-9` and `_`, starting with a letter. Unique among all packs. |
| `display`, `display_zh`, `description` | Names (at most 80 characters) and one line (at most 300) that says what belongs here, for people and for agents that choose a collection. Only `display` is required. |
| `category` | One of `sleep`, `activity`, `cardio`, `metabolic`, `labs`, `nutrition`, `symptoms`, `meds`, `finance`, `work`, `documents`, `media`, `travel`, `culture`, `other`. |
| `key` | Up to 4 fields that together identify a record. Two records that agree on all of them are one. A record that lacks one of them falls back on the recipe's `key_field`, or stands for itself. |
| `time` | The `date` or `datetime` field that says when it happened. |
| `title` | The `text` field a record is called by. |

| Key of a field | Meaning |
|---|---|
| `id` | As above, and not a word SQL reserves (`order`, `from`), nor `local_date`, `item_id`, `raw_id` or anything starting with `record_`. |
| `type` | See below. |
| `display`, `display_zh`, `description` | As above. |
| `required` | `true` if a record should always have it. |
| `currency` | For `money`: the currency of an amount that names none. |
| `choices` | For `text`: the only values accepted (at most 50). |

| Type | Accepts | Columns of `v_c_<id>` |
|---|---|---|
| `text` | Text; a list of names becomes one text | `f` |
| `integer`, `number` | `412`, `4.5`, `"1,024"` | `f` |
| `boolean` | `true`, `false`, `"yes"`, `"no"`, `"是"`, `"否"` | `f` (1 or 0) |
| `date` | `2026-11-02`, `2026/11/2`, or a date-time | `f` |
| `datetime` | RFC 3339, `2026-11-02 18:30`, a date alone, Unix seconds or milliseconds | `f` (local time), `f_utc` (empty when the offset is not known) |
| `money` | `{"amount": "12.50", "currency": "CNY"}` or `"12.50 CNY"` | `f_minor` (exact, in minor units), `f_currency`, `f_text`, `f` (for display) |

Amounts are exact: nothing is rounded, and an amount with more decimals than
its currency has does not fit. Add them up with `sum(f_minor)` per
`f_currency`. They are not added to the spending from payment exports.

Two things fill a collection:

- a sync recipe that names it and maps its fields
  ([docs/sync.md](docs/sync.md#filling-a-collection)). When a record comes
  back in a later response, the newest response wins;
- a decision to file an item (an uploaded screenshot, a synced mail) as a
  record. Filing an item again replaces its record, and a filed record
  stands before a synced one. The decision is kept in the vault.

A synced value that does not fit its field is never dropped in silence: the
record is kept, the field is empty, and `record_problems` names the field
and the reason. `mirrorself schema` counts such records and shows what is
wrong with a recipe's mapping (a path no record has, a required field that
is not mapped). A filing that does not fit is refused.

Every view also has `record_id`, `local_date`, `record_origin` (`sync` or
`filed`), `record_problems`, and `item_id` and `raw_id` for citations.
`v_records` spans all collections:

```bash
./target/release/mirrorself sql "SELECT local_date, collection, title FROM v_records ORDER BY local_date DESC"
```

Adding, editing or removing a collection reads the records again from the
items and filings already stored. No report is extracted again and nothing
is fetched, unless the pack also holds analytes: then any edit to the file
counts as an edit to those, so keep the two in separate files. When a pack
is removed its view and records go, and the raw data and the filings stay:
put the pack back and the records are back.

### What a pack can and cannot do

- It adds; it never overrides. A code, a name or a collection that is
  built in or that another pack already has is an error, as are an unknown
  key, a LOINC code with a wrong check digit and a factor that is not a
  positive number. A pack with an error stops every command with a message
  that names the file and the entry, rather than running with half a
  dictionary.
- It can name units the engine does not know (`ug/dL`, `kU/L`). A unit
  nobody has named is read as a word, not a unit. In a printed table the
  row then waits for review without its unit. In a clinic app's screenshot,
  where the unit is glued to the number (`62.5kU/L`), the row has no
  readable value and is not kept at all, so it never reaches the review
  queue: naming the unit is what makes that row readable.
- Flags and reference ranges still come only from the report. A pack has
  nowhere to put a range or a judgment.
- Names and descriptions from a pack appear in results and in the
  `mirrorself://schema` resource as the pack wrote them (one line each).
  They never go into a tool description. Install packs you have read.
- A running `mirrorself serve` reads the packs again the next time it
  processes something (an upload, a sync). Restart it to apply a change at
  once.

Packs do not add qualitative words, layout rules, rules that recognise a
file as a record, or code; see "Not yet".

## Not yet

Reading Apple Health directly on the phone (the rest of M3; the app opens a
home but sends it no health data), signed and published builds of the apps,
remote MCP with OAuth 2.1 grants, scopes and
redaction (M4), device mode (M5), Android and Huawei import (M6), LLM
extraction providers for lab reports,
cloud storage adapters, FHIR and Parquet export, and vector search.
Schema packs are the first piece of an engine that users extend; so far
they add lab analytes, units and kinds of record. Plugins that run code,
packs that say how to read a kind of document, daily metrics from a
collection (`GROUP BY local_date` over its view gives the same numbers),
other storage backends and any user interface for packs are not there.
An uploaded report is recognised by its content, but there is no way yet to
overrule that for a whole file: a file wrongly filed as a report has its
values rejected one by one (`mirrorself review reject`), and bytes already
stored as a plain file cannot be declared a report afterwards. Screenshots
of one visit are separate documents. The text of any other screenshot is
found, but nothing reads a shop, an amount or a date out of it: the item
keeps its file name as title and waits for you to say what it is.

The multi-source demo has been tested on synthetic data only. Nothing here
has been run against a real Alipay export, a real GitHub account or a real
model, and the PDF and EXIF readers are small hand-written parsers that
handle ordinary files, not every variant.

## Layout

```text
crates/core     schema, vault, storage, source registry, importers, pipeline,
                scheduled sync, model enrichment, OCR model providers, QueryService
crates/server   REST API (axum), upload page, web console and MCP server (stdio)
crates/cli      the mirrorself binary
apps/           the iPhone, iPad and Mac apps (apps/apple) and the Android app
                (apps/android)
fixtures/       synthetic fixtures used by the tests, one folder per source
                (checkup reports: fixtures/reports)
examples/       schema packs to start from (examples/schema), also in the binary
docs/           the demo plan and one guide per source and feature
tools/          fixture generators (synthetic reports: render.swift, regenerate.sh)
                and a throwaway home for trying the apps (tools/apps)
```

See `AGENTS.md` for build and test commands and project conventions.
