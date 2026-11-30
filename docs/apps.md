# Web console and macOS app

Two ways to look at a home without an agent. Both are clients of the REST API
(`/v1`), so they see exactly what an API client sees, their reads go through
`mirrorself_server::tools::call` and the audit log, and neither adds a new way
in.

| Section | What it shows | Endpoints |
| --- | --- | --- |
| Overview | Latest key values with their 28-day baselines, what the vault holds, notable days, devices, coverage | `overview`, `timeline?types=metric_deviation` |
| Timeline | Every source on one line, grouped by day, filterable by type and range | `timeline` |
| Metrics | A chart per metric with its baseline and the days 2 SD or more from it; metrics can be stacked on the same dates | `metrics`, `metrics/{code}/series` |
| Money | Counted spend, daily spend, categories, merchants, every transaction | `transactions`, `metrics/ms:spend/series` |
| Labs | Reports, and each analyte across reports with each report's own printed range and flag | `documents`, `labs`, `labs/compare` |
| Review | Extracted lab values held back, with confirm, edit and reject | `review`, `POST review/{id}` |
| Files | Documents, notes and photos with the text and place read from them | `items?include_text=true` |
| Search | Full-text search | `search` |
| Audit log | Who read what | `audit` |

Health guardrails hold here too: flags and ranges are shown as printed on the
report, never judged, and wording stays descriptive (values, baselines,
standard deviations).

## Web console

Served by `mirrorself serve` at `http://127.0.0.1:12500/` on loopback only;
the LAN upload listener does not serve it. The page, `console.js` and
`console.css` are static and contain no data. The script asks for the API
token, keeps it in session storage (local storage only if "Remember on this
browser" is ticked), and sends it as a bearer token.

The content security policy allows scripts and styles from the page's own
origin only, and the script inserts everything from the API as text: titles,
file text and merchant names come from imported files. "Original" downloads
the decrypted file from `/v1/raw/{id}`.

## macOS app

`apps/macos` is a SwiftUI app (macOS 14 or later) built with Swift Package
Manager. `apps/macos/build.sh` builds the `mirrorself` binary and the app and
puts both in `apps/macos/build/MirrorSelf.app` (the binary in
`Contents/Helpers`), signed ad hoc for local use.

On launch the app opens the home chosen with File → Open Home… (remembered),
else `$MIRRORSELF_HOME`, else `~/.mirrorself`, and reads its `api.token`.
Then:

- If a server already answers on 127.0.0.1:12500 and accepts the token, the
  app uses it.
- If a server answers but refuses the token, it serves another home; the app
  says so and does not touch it.
- Otherwise the app runs `mirrorself --home <home> serve --addr
  127.0.0.1:12500` and stops it (SIGINT) when it quits. If the port is held by
  something else, `serve` fails and the app shows its message.

The binary is looked up in `$MIRRORSELF_BIN`, the app bundle,
`~/.cargo/bin`, `/opt/homebrew/bin` and `/usr/local/bin`. View → Open Web
Console (⇧⌘O) opens the same home in the browser.

To open the synthetic demo home directly:

```bash
defaults write app.mirrorself.MirrorSelf homePath ~/.mirrorself-demo
```
