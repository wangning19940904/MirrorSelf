# Web console

A way to look at a home without an agent. It is a client of the REST API
(`/v1`), so it sees exactly what an API client sees, its reads are written to
the audit log, and it adds no new way in. The apps in
[`apps/apple`](../apps/apple/README.md) and
[`apps/android`](../apps/android/README.md) have the same sections.

| Section | What it shows | Endpoints |
| --- | --- | --- |
| Overview | Latest key values with their 28-day baselines, what the vault holds, notable days, devices, coverage | `overview`, `timeline?types=metric_deviation` |
| Timeline | Every source on one line, grouped by day, filterable by type and range | `timeline` |
| Metrics | A chart per metric with its baseline and the days 2 SD or more from it; metrics can be stacked on the same dates | `metrics`, `metrics/{code}/series` |
| Money | Counted spend, daily spend, categories, merchants, every transaction | `transactions`, `metrics/ms:spend/series` |
| Labs | Reports and imaging studies with what was recognised about them, and each analyte across reports with each report's own printed range, flag and panel | `documents`, `labs`, `labs/compare` |
| Review | Extracted lab values held back, with confirm, edit and reject | `review`, `POST review/{id}` |
| Files | Documents, notes and photos with the text and place read from them; adds files | `items?include_text=true`, `POST upload` |
| Search | Full-text search | `search` |
| Audit log | Who read what | `audit` |
| Account | Who is signed in, and on which devices; ends their sessions | `auth/session`, `auth/sessions` |

Health guardrails hold here too: flags and ranges are shown as printed on the
report, never judged, and wording stays descriptive (values, baselines,
standard deviations). Lab values are never rounded: they are shown as the
report prints them (`value_as_printed`, 4.20 and not 4.2), and one without
printed text, such as a value corrected in review, is a plain number with a
decimal point and no grouping, whatever the browser's language.

## How it is served

Served by `mirrorself serve` next to the REST API, at
`http://127.0.0.1:12500/`. Keep that address on loopback (`serve` warns about
any other); to reach it from elsewhere, see
[public-access.md](public-access.md). The LAN upload listener does not serve the console. The page, `console.js` and
`console.css` are static and contain no data. The script signs in with
Google, when [the home has it](google-sign-in.md), or asks for the API token.
It keeps the session or the token in session storage (local storage only if
"Stay signed in on this browser" is ticked), and sends it as a bearer token.
*Sign out* also ends the session at the home.

The content security policy allows scripts and styles from the page's own
origin only, and the script inserts everything from the API as text: titles,
file text and merchant names come from imported files. "Original" downloads
the decrypted file from `/v1/raw/{id}`.
