# Phone upload

Send files from a phone to your hub: a photo you just took, a checkup PDF, a
bill CSV, a Health export. There is no app to install. The hub serves a small
web page, and the phone opens it in Safari or Chrome over the local network.

Each file is stored in the encrypted vault through the same path as
`mirrorself import auto`: a source that recognises the file claims it (an
Apple Health export becomes `apple_health_export`, an Alipay bill
`alipay_bill_csv`), and anything else is kept under a generic kind
(`file_pdf`, `file_image`, `file_text`, `file_other`). The pipeline runs
right after each upload.

A PDF or an image may be a checkup report: a clinic's PDF, a photo of a lab
sheet, a screenshot of the clinic's app or of an imaging viewer. Nothing in
its bytes says so, so it is stored under its generic kind like any other
file and then read on the hub (OCR, on the hub itself). When its content
shows lab rows or an imaging viewer's overlay it is also filed as a checkup
report or an imaging study, dated by the report and not by the upload, and
the page says so: "Recognised as a checkup report dated 2025-08-21: 2
values stored, 1 more to review on the hub". Values that need a second look
wait in the review queue (`mirrorself review list`). A file that is not a report
stays a file, and the text read from it is kept with it: a screenshot of an
order or a ticket is found by its words in search, and waits in
`mirrorself items review` until someone says what it is. A file that cannot
be read simply stays a file; that is not an upload error. See "Uploads"
under "Checkup reports" in the README for the rule and for
`[ocr] recognise_uploads = false`, which turns all of this off.

## Turn on LAN access

By default the hub listens on loopback only (`127.0.0.1:12500`), so a phone
cannot reach it. To allow uploads from the local network, add `lan_addr` to
`[server]` in `mirrorself.toml`:

```toml
[server]
addr = "127.0.0.1:12500"
lan_addr = "0.0.0.0:12501"   # all interfaces; or this computer's LAN IP, e.g. "192.168.1.20:12501"
```

Then start the hub:

```bash
mirrorself serve
```

It prints the addresses and a pairing code:

```text
warning: the upload page is reachable from the local network at 0.0.0.0:12501 over plain HTTP; ...
mirrorself REST API listening on http://127.0.0.1:12500/v1
upload page on this computer: http://127.0.0.1:12500/upload
upload page for your phone:   http://192.168.1.20:12501/upload
pairing code: 4831-0927  (enter it on the upload page; it works once, and a new one is printed after each use)
```

Only the upload page, pairing and the upload route exist on `lan_addr`. The
read API (`/v1/overview`, `/v1/timeline`, `/v1/query/sql`, `/v1/raw/…` and
the rest) stays on loopback and answers 404 on the LAN address.

`lan_addr` must use a different port from `addr`; 12501 is the port reserved
for it in MirrorSelf's block (12500–12599). If the port is taken, `serve`
fails instead of picking another one. Remove `lan_addr` to go back to
loopback only.

## Pair the phone

1. Open the "upload page for your phone" URL on the phone (opening the bare
   address redirects to `/upload`).
2. Type the 8-digit pairing code that `mirrorself serve` printed.
3. Take a photo or choose files. Each file shows its progress, then what it
   was stored as ("Stored as PDF document", "Already on the hub (Apple Health
   export)") or the error, with a Retry button for failures.

How pairing works:

- The long-lived API token (`api.token`) is never typed on the phone, put in
  a URL, or accepted on the LAN address.
- The pairing code is single-use. It is replaced after a successful pairing,
  after five wrong attempts, and when it has gone unused for 10 minutes (the
  next attempt with it then fails); each new code is printed on the hub's
  console. To pair a second phone, use the
  newest code.
- Pairing attempts are limited to 10 a minute from all clients together
  (HTTP 429 with `Retry-After` beyond that).
- A pairing gives the page a session credential that can only upload. It
  cannot read anything: the read API answers 403 for it. It expires after
  `server.upload_session_minutes` (12 hours by default). Sessions are held in
  the hub's memory only, so restarting `mirrorself serve` signs every phone
  out; the page notices and asks for a new code.
- "Unpair this phone" ends the session on the hub.
- `pairing = false` under `[server]` turns pairing off at the API's own
  address, for a home that strangers can reach
  ([public-access.md](public-access.md)). `lan_addr` still pairs.

## Security boundary

The LAN listener speaks **plain HTTP**. Anyone on the same network can watch
the traffic: they can read the files you upload and could capture a session
credential and upload files of their own until it expires. They cannot read
your data through the hub, because the LAN address serves no read routes and
a session cannot read. Pairing codes are short-lived and single-use.

Use LAN access on a network you trust, such as your home Wi-Fi. For anything
else (a shared office, a café, access from outside the house), do not open
`lan_addr` to that network. Instead, reach the hub through a tailnet (for
example Tailscale, with `lan_addr` set to the tailnet address) or put a
TLS-terminating reverse proxy in front of it
([public-access.md](public-access.md)). TLS and tunnels are not part of
MirrorSelf itself.

Every pairing and upload is written to the audit log (`mirrorself audit`):

| Field | Value |
|---|---|
| `actor` | `upload-page` for phone sessions, `rest` for the API token |
| `client_id` | `session-<id>@<phone IP>`, `unpaired@<IP>` for refused pairings, or `bearer-token` |
| `action` | `pair`, `upload`, `unpair` |
| `scope` | `upload:write` |
| `rows` | for `upload`, the number of bytes; 1 or 0 for `pair` |
| `outcome` | `ok`, `denied` (wrong or expired pairing code) or `error` (too large, empty, failed import) |

File names can be personal, so the log stores only a digest of the request,
never the name, and never the file contents.

## Limits

- One file per request, up to `server.upload_max_bytes` (256 MiB by
  default). The page refuses larger files before sending them. The server
  answers 413 at once when `Content-Length` is over the limit (a client that
  keeps sending may then see the connection reset instead of the 413, so
  check the limit first: `max_bytes` from `/v1/pair` or `/v1/session`). A
  body without a declared length stops being buffered at the limit, and the
  rest is read and discarded, up to another limit's worth, so the 413
  arrives. Other refusals (401, 403, 400) also read and discard the body
  first, so a phone sees "pair again" rather than a network error. The file is held in memory while
  it is imported, so peak memory use is a few times the file size.
- Uploads are processed before the response returns. A multi-year Health
  export can take a few minutes; keep the page open until it reports the
  result. If the pipeline reports a problem, the file is still stored and the
  page shows the error next to it.
- Where the hub has OCR, every uploaded PDF and image is read, for its text
  and to see whether it is a report, up to 80 pages and 64 MiB: on an M-series Mac mini, under
  a second for a screenshot and about 0.7 s per scanned page. A long
  scrolling screenshot is read in bands, about a second each. A batch of
  holiday photos takes that much longer.
- Re-uploading identical bytes stores nothing new (`created: false`, "Already
  on the hub").
- No QR code, native app, TLS, or remote access.

## API

For scripts on the hub itself, the API token works on the loopback address:

```bash
curl -H "Authorization: Bearer $(cat ~/.mirrorself/api.token)" \
     -H "X-File-Name: checkup.pdf" \
     --data-binary @checkup.pdf http://127.0.0.1:12500/v1/upload
```

| Route | Credential | Purpose |
|---|---|---|
| `GET /upload` | none | The upload page |
| `POST /v1/pair` | none (`{"code": "48310927"}`) | Returns `{session, expires_in, max_bytes}` |
| `GET /v1/session` | session | Remaining lifetime and the current limit |
| `POST /v1/unpair` | session | Ends the session |
| `POST /v1/upload` | session, or the API token on loopback | Stores one file |

`POST /v1/upload` takes the file as the raw request body. The name goes in
`X-File-Name` (percent-encoded UTF-8, as `encodeURIComponent` produces) or in
`?name=`. Only its last path component is kept. The response (201 when the
file is new, 200 when it was already stored) is:

```json
{
  "raw_id": "1b233f70…",
  "created": true,
  "bytes": 200036,
  "source": "file",
  "kind": "file_pdf",
  "name": "体检报告 2026.pdf",
  "errors": [],
  "recognition": {
    "recognised": true,
    "as": "checkup_report",
    "document_id": "doc_52009beb…",
    "issued_at": "2026-03-18",
    "results": 16,
    "pending_review": 3,
    "rows_without_value": 0
  }
}
```

`errors` lists processing problems for this file, as
`{processor, status, error}`. `recognition` is present when the hub looked
at a PDF or an image: either the block above (`as` is `checkup_report` or
`imaging_study`; the counts are as extracted, before any review: `results`
were accepted and `pending_review` wait in the queue), or
`{"recognised": false, "reason": "…"}` with `not_a_report`, `ocr_failed`,
`unsupported_format`, `too_many_pages` or `too_large`. It is absent for
other kinds of file, on a hub without OCR, and when recognition is off. It
holds a type, a date and counts worked out from the file that was sent, and
never the document's text, so an upload session still reads nothing it did
not send. Error responses are `{"error": "…", "code": "…"}`
with `code` one of `pair_required`, `token_not_allowed`, `wrong_code`,
`code_expired`, `rate_limited`, `too_large`, `empty`, `bad_name`,
`interrupted`, `import_failed`.
