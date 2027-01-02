# Plan: Google sign-in and apps for Mac, iPhone and Android

Status: all three parts are built and merged into one branch (2027-01-02). The
iPhone, Mac and Android apps were tried against one home with a stand-in for
Google: signing in, ending another device's session, signing out. Not tried:
the real Google, a home at an `https://` address, a real phone. This page is the
contract between the three workstreams that built it (server, Apple, Android).
It replaces the line in `docs/extension-plan.md` that pauses the macOS app.

## Goal

Open your own home from a Mac, an iPhone or an Android phone, and sign in
with your Google account instead of pasting the API token.

## How sign-in works

A home is self-hosted, so there is no central MirrorSelf service to register
apps with. **The home itself is the Google client.** Its owner creates one
OAuth client of type *Web application* for it. The apps know only the home's
address; they hold no Google client id, no Google SDK and no Google token.

```text
app ── opens the system browser ──> home /auth/google/start
                                    home ── redirect ──> Google (choose account)
                                    home <── code ────── Google
                                    home ── exchanges the code with Google itself
app <── app.mirrorself:/signed-in?code=… ── page "Open MirrorSelf"
app ── POST /v1/auth/token {code, verifier} ──> home
app <── session token, used as the bearer token from then on
```

The web console is a client like the others; it comes back to `/`.

Google says who somebody is. Who may enter is decided by
`allowed_emails`, which is empty until the owner fills it, and empty admits
nobody.

## HTTP contract

All of it is on the loopback/public router only, never on the LAN upload
listener. Errors are `{"error": "<sentence>", "code": "<stable code>"}`.

### `GET /v1/auth/config` (no authentication)

`{"version": 1, "methods": ["google", "api_token"]}`. `google` is listed only
when it is set up. A server older than this contract answers 401 or 404: the
apps then offer the API token only.

### `GET /auth/google/start` (opened in the system browser)

| Query | |
|---|---|
| `client` | `web`, `ios`, `macos` or `android`; anything else is refused |
| `challenge` | base64url SHA-256 of the app's verifier, no padding (43 characters) |
| `state` | the app's own random value, 16 to 128 characters of `[A-Za-z0-9_-]`, returned unchanged |
| `device` | what to call this device in the list of sessions, at most 64 characters |

Redirects to Google.

### `GET /auth/google/callback` (Google redirects here)

Ends in one of two ways, for success and failure alike:

- `client=web`: redirect to `/#/signed-in?code=…&state=…` or
  `/#/signed-in?error=<code>&state=…`
- an app: a page that names the account and, as the app's own words, the
  device, with a button whose
  link is `app.mirrorself:/signed-in?code=…&state=…` (or `?error=…&state=…`).
  The address is fixed in the server; it is never taken from the request.

Error codes: `cancelled`, `not_allowed` (the account is not in
`allowed_emails`), `expired`, `google_failed`.

### `POST /v1/auth/token` (no authentication)

`{"code": "…", "verifier": "…"}`. The verifier is 43 to 128 characters of
`[A-Za-z0-9._~-]`. A code works once and for two minutes. The way from
`/auth/google/start` to the callback may take ten minutes; after that the
browser shows that the sign-in has expired, and no code comes back.

200: `{"token": "mss_…", "session_id": "…", "email": "…", "device": "…", "expires_at": "<RFC 3339>"}`
400 `invalid_code`, 403 `not_allowed` (the account lost access in the
meantime), 429 with `Retry-After`.

### Sessions

A session token is accepted wherever the API token is. It ends after 30 days
without use.

| | |
|---|---|
| `GET /v1/auth/session` | The caller: `{"method": "google", "session_id", "email", "client", "device", "created_at", "last_used_at", "expires_at"}`, or `{"method": "api_token"}` |
| `GET /v1/auth/sessions` | `{"sessions": [ … the same fields plus "current": bool ]}` |
| `DELETE /v1/auth/sessions/{id}` | Ends one: `{"ended": true}`; 404 if there is none |
| `POST /v1/auth/sign-out` | Ends the caller's own session: `{"ended": true}` |

Any route answers 401 `sign_in_required` once the session has ended. An app
then forgets the token and shows its sign-in screen. Upload-only sessions
(`/v1/pair`) stay what they are.

## Settings on the home

```toml
[auth]
session_days = 30                     # optional

[auth.google]
client_id = "….apps.googleusercontent.com"
allowed_emails = ["you@example.com"]  # exact addresses, case ignored
# For tests only; refused unless both are http:// on a loopback address:
# authorize_url, token_url
```

- `mirrorself auth google set-secret` reads the client secret on stdin and
  seals it. It goes in **its own** file with its own key label, not in
  `sync-secrets.json`: a sync recipe can name any secret there, and an agent
  can propose a recipe.
- `mirrorself auth sessions` lists sessions, `mirrorself auth revoke <id>`
  and `--all` end them. A running `serve` obeys at the next request.
- `serve` reads all of this once, when it starts. A change, such as an address
  taken off `allowed_emails`, counts from the next start.
- The redirect address is `<public_url>/auth/google/callback` for a request
  to the public host name, and the loopback address the request named
  otherwise. Nothing else in a request influences it.
- The first sign-in with an allowed address remembers Google's `sub` for it.
  Another `sub` with the same address is refused later: Google says to
  identify people by `sub`, and addresses get reassigned.
- Only the SHA-256 of a session token is stored. Sessions survive a restart.
  They are not in the index, which may be deleted and rebuilt at any time.

## Rules for the apps

- **Sign-in screen:** the home's address, *Continue with Google* when
  `methods` lists it, and *Use the API token instead*.
- **Addresses:** `https://` only. `http://` is accepted for `localhost`,
  `127.0.0.1` and `[::1]` (and `10.0.2.2` in Android debug builds).
- **System browser:** `ASWebAuthenticationSession` on Apple, Custom Tabs on
  Android. Never a web view. Check `state` before the code is used; a new
  verifier and state for every attempt.
- **Tokens:** Keychain on Apple (this device only, not synced), a key in the
  Android Keystore on Android. Never in preferences, logs, URLs or backups.
- **No copy of the data:** nothing from the API is written to disk, except a
  file the user chooses to save. HTTP caches are off.
- **The REST API is the contract.** Read the fields you show, ignore the rest.
- **Health guardrails** (AGENTS.md): flags and ranges exactly as printed on
  the report, never judged or coloured by comparison; wording stays
  descriptive; lab values are never rounded. Show `value_as_printed`; when it
  is null or missing, `value` with a decimal point and no grouping, whatever
  the device's region; without a value, `value_text`.
- **Text from the API is data.** It is shown as plain text: no links made
  from it, no Markdown, no HTML.
- Sections, in the order and with the wording of the web console
  (`docs/apps.md`): Overview, Timeline, Metrics, Money, Labs, Review, Files,
  Search, Audit log. Files also adds files (`POST /v1/upload`, raw body,
  `x-file-name` percent-encoded). Plus *Account*: who is signed in, the other
  signed-in devices with *End session*, and *Sign out*. *Sign out* is there
  also when the home does not answer: it may have moved.
- The interface is in English, like the console. Follow the platform's own
  conventions, light and dark, and large text sizes.

## Who owns what

| | Server | Apple | Android |
|---|---|---|---|
| Folders | `crates/`, `deploy/` | `apps/apple/` (moves `apps/macos/` there) | `apps/android/` |
| Docs | `docs/google-sign-in.md`, `docs/public-access.md`, `docs/apps.md` (console part), README, AGENTS.md | `apps/apple/README.md` | `apps/android/README.md` |
| Port | 12520, fake Google 12530 | 12521, 12531 | 12522, 12532 |

- Work on your own branch and commit there. Do not push, open a pull request
  or merge another branch.
- The server workstream is done by the session that started the other two;
  `docs/apps-plan.md` and `tools/apps/` are its files too. If the contract is wrong or unclear, ask it; don't work
  around it.
- **Never open a real home** (`~/.mirrorself`, `~/.mirrorself-demo`) or the
  public deployment. `tools/apps/dev-home.sh` makes a throwaway one.
- Made-up names and values only. No account names, hosts or credentials of
  the owner in code, tests, docs or commit messages.

## Trying it

```bash
tools/apps/dev-home.sh /path/to/new-folder 12521
```

fills a new home with synthetic data, sets it up for `tools/apps/fake-google.py`
(a stand-in for Google's two endpoints that admits `owner@example.com`), and
serves both until Ctrl-C. `MIRRORSELF_BIN` names the binary to use (default:
`target/debug/mirrorself`).

An iOS simulator reaches the Mac at `127.0.0.1`. An Android emulator does
after `adb reverse tcp:12522 tcp:12522 && adb reverse tcp:12532 tcp:12532`,
which keeps the same address in the app, the home and the fake Google.

## Integration

The three branches are merged and sign-in is tried on all clients against one
home with the fake Google, then the whole test suite runs. Trying it with the
real Google needs the owner's OAuth client.
