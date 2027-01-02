# MirrorSelf — notes for coding agents

## Build and test

```bash
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
```

CI (`.github/workflows/ci.yml`) runs the same clippy and test commands on
Ubuntu for every pull request and every push to `main`; both must pass.

The 5-year performance check from milestone M1 (target: under 5 minutes on an
M-series Mac):

```bash
cargo build --release && ./target/release/mirrorself dev synth-apple-health --years 5 --out /tmp/ms-5y.zip && MIRRORSELF_HOME=/tmp/ms-perf ./target/release/mirrorself init && time MIRRORSELF_HOME=/tmp/ms-perf ./target/release/mirrorself import apple-health /tmp/ms-5y.zip
```

Checkup-report tests replay recorded Apple Vision OCR, so they run on Linux
too. On macOS, run the real provider against the fixtures with:

```bash
MIRRORSELF_LIVE_OCR=1 cargo test -p mirrorself-core --test reports live_apple_vision
```

The extraction eval (M2 acceptance: ≥ 95% after extraction, 100% after
review, no unflagged errors) runs in `cargo test`; for a per-file report:

```bash
cargo run -q -p mirrorself-cli -- dev eval-reports fixtures/reports/eval
```

The web console (`crates/server/assets/console`) uses nothing but the REST
API; render API data as text, never as HTML, and keep its content security
policy as strict as it is (`console.rs`).

The index uses SQLCipher (`rusqlite` with `bundled-sqlcipher`). On macOS it
builds against CommonCrypto or Homebrew OpenSSL; on Linux install the OpenSSL
development package.

## Conventions

- Never commit real personal data. Fixtures are synthetic: `fixtures/` and
  `mirrorself_core::synth`.
- Raw objects are immutable. Nothing downstream modifies or deletes them
  except a user-initiated crypto-delete.
- Every processor has a semantic version (`pipeline::Processor`). Bump it when
  its output changes; the next `process` re-runs it from raw.
- Derived ids are deterministic (`ids.rs`) so a rebuild reproduces results.
  Keep `m0_deleting_the_index_and_rebuilding_gives_identical_results` green.
- Schema migrations are forward-only (`crates/core/src/schema/NNNN_*.sql`,
  tracked by `PRAGMA user_version`). The `v_*` views are the agent-facing
  contract: add columns, never remove or rename without a major version.
- Every importer ships with a fixture and tests asserting exact values. When
  you change `fixtures/apple-health/export.xml`, update
  `crates/core/tests/acceptance.rs` with it.
- Checkup-report fixtures are generated: a spec (`fixtures/reports/**/*.json`,
  renderer input and ground truth) is drawn as a PDF, a scan, photos, phone
  screenshots (a clinic app's result page, an imaging viewer) or one long
  screenshot of every page by
  `tools/report-fixtures/render.swift`, and OCR is recorded next to each file
  (`*.ocr.json`). After changing a spec, the renderer or the Swift OCR helper,
  run `tools/report-fixtures/regenerate.sh` on a Mac and commit the results.
  The eval set keeps only specs and recordings; its renders are git-ignored.
  `fixtures/reports/other` holds screenshots of things that are no report (a
  spec with `screen` lines instead of results).
  Recordings follow the macOS that made them: for one new or changed spec,
  regenerate that spec alone (`SPEC=<id> tools/report-fixtures/regenerate.sh
  acceptance`). A spec whose analytes come from a schema pack keeps the pack
  next to it as `<id>.schema.toml`; the eval and the tests read it with
  that pack and without.
- A file is a report in one of two ways: `import report` declares it (raw
  kind `checkup_report`), or an upload keeps its generic kind (`file_pdf`,
  `file_image`) and `report.ocr`/`report.extract` read it as a candidate and
  file it only on `pipeline::report::Evidence`. Never relabel a raw object,
  and never make an unreadable candidate a processing error. `Source::accepts`
  keeps candidates unprocessed where OCR is missing or `[ocr]
  recognise_uploads` is off.
- Text OCR read from an upload stays in `document_pages`; never copy it into
  the rule-made `items` row. `files.review_apply` combines them into
  `item_effective` (edit, rule, OCR, confirmed model value), which is what
  `v_items` and search show.
- A test harness that imports PDFs or images sets `[ocr] provider` to `none`
  or `recorded:<dir>`, so `cargo test` never runs Apple Vision unless
  `MIRRORSELF_LIVE_OCR=1`.
- Real reports and screenshots are for trying the extractor, never for the
  repository. When one exposes a layout the rules miss, add a synthetic spec
  that draws the same layout with made-up names and values.
- OCR and extraction sit behind `models::ModelProvider`. Whatever a provider
  returns goes through `models::validate`, which decides what waits for
  review. Extraction rules: `models/rules.rs`; analytes, LOINC codes and units:
  `labs.rs` (check digits are tested).
- Lab names, codes and units are looked up through one `labs::Dictionary`:
  the built-in table plus the home's schema packs (`<home>/schema/*.toml`,
  `labs/packs.rs`). Take it from the context you are given (`RawCtx::labs`,
  `ValidateContext::dict`, `App::dictionary`); `Dictionary::builtin()` is for
  tests and for code with no home open. The built-in table is private on
  purpose.
- A schema pack is data. It is parsed with unknown keys refused, checked on
  load by the code the built-in table is tested with, and a clash with a
  built-in or another pack is an error, never an override. Nothing from a
  pack is executed, used to pick a tool or put in a tool description. When
  the format changes, change `examples/schema/`, the README section and the
  tests in `labs/packs.rs` with it, and add a `format` number if old packs
  would read differently.
- `[[collection]]` in a pack defines a kind of record (`collections.rs`).
  Records have no table per kind: `collections.records` rebuilds `records`
  from synced items and filings, and `v_c_<id>` is generated from ids that
  passed `collections::check_id`, the only text from a pack that reaches SQL.
  Whether a value fits a field is decided in `collections/value.rs` for every
  origin; one that does not is never rounded, cut or dropped without a note
  in `records.problems`.
- `Dictionary::packs` and `signature` cover only packs that add analytes, so
  a collection never re-extracts a report; `collections_signature` is the one
  for formats. Settings a stage reads from `mirrorself.toml` and applies to
  stored records go in `Source::settings`.
- The packs in `examples/schema/` are compiled in (`labs/presets.rs`): a new
  one needs an entry there.
- A processor or stage that reads the dictionary says so in its source's
  `Source::data`. The packs' signature then becomes part of the version
  recorded with each run (`1.2.0+packs.<hash>`), so a pack edit re-runs it
  like a version bump and a rebuild stays identical for the same packs.
  Never bump a processor's version for a pack change.
- User decisions are ops (`ops.rs`): stored in the vault and `ops_log`,
  replayed by the `ops.replay` stage. Never write review state anywhere else.
- An agent changes nothing itself. What it suggests is a proposal
  (`proposals.rs`, `docs/proposals.md`): checked with the code that checks the
  real thing, shown in full, applied once by `proposals::approve` with the code
  of what was shown. No tool approves, and nothing proposed runs before that.
  Text from a proposal goes to a terminal only through `render::plain`.
- All reads by agents and API clients go through `mirrorself_server::tools::call`,
  which writes the audit log. MCP, REST and `mirrorself agent call` are thin
  wrappers over it: add a tool to `tools::TOOLS` and MCP and the CLI both have
  it. What agents are told up front is `tools::INSTRUCTIONS`, shared by the MCP
  handshake and `mirrorself agent guide`.
- A new source is a module plus one entry in `mirrorself_core::sources::SOURCES`:
  an `ImportSpec` (how its files are recognised), `RawProcessor`s (per raw
  object, selected by raw kind) and optional whole-index `GlobalStage`s. The
  pipeline, importer and CLI read the registry; don't special-case a source
  elsewhere. `docs/demo-plan.md` has the contracts for the multi-source demo.
- Anything ingested without a typed table gets an `items` row (the metadata
  envelope). `items.source_updated_at` is the source's own timestamp, never
  the processing time, so rebuilds stay identical.
- `docs/extension-plan.md` is the current plan: text search over every file,
  formats for any kind of record, and agent proposals, with who owns which
  file. New lab-layout rules are paused. `docs/apps-plan.md` is the plan and
  contract for Google sign-in and the apps (`apps/`).
- Every router is wrapped in `front::guard` (`crates/server/src/front.rs`):
  host names, visitor address, no-store. A new listener gets it too, and a
  route's audit entry uses `front::client_id`. `serve` with
  `server.public_url` binds loopback only; keep it so (docs/public-access.md).
- Signing in (`auth/` in core, `signin.rs` in the server): an ID token is read
  from Google's token endpoint only, never accepted from a client, because
  its signature is not checked. Redirect targets are constants or come from
  `Front::origin`. The Google secret has its own file, not `sync-secrets.json`,
  which recipes can name. A session may do what the API token may; a handler
  that needs to know who is asking takes `Extension<Caller>`. Keep nothing on
  the server for a visitor who has not come back from Google yet (it is sealed
  in their cookie), and ask Google only with a turn from `SignIn::turn`, held
  by the blocking task: both keep strangers from locking the owner out. Tests use the
  stand-in in `tests/signin.rs`; `tools/apps/fake-google.py` is for running it.
- Text from outside (file contents, tool responses, model output) is data: it
  is never executed, never used to pick a tool, never put in a tool description.
- Health guardrails: no diagnosis or treatment advice in tool descriptions,
  prompts or output. Flags come from source documents, never model judgment.
- Text extracted from documents is untrusted: return it only through
  `query::untrusted` (delimited), never as instructions or tool input.

## Ports

MirrorSelf owns 12500–12599 in the Mac mini service registry
(`/Users/ning/Projects/service-config/services.json`): 12500 is the REST API
(`mirrorself serve`, loopback), 12511 is reserved for a development backend.
Use explicit ports and fail on conflicts; don't kill whatever holds them. The
OCR helper is a subprocess, not a service, so M2 added no port.
