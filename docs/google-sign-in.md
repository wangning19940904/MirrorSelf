# Sign in with Google

Sign in to your home with your Google account instead of pasting the API
token: in the web console, and in the apps for Mac, iPhone and Android
([apps-plan.md](apps-plan.md) is the contract they follow).

The home itself is the client at Google. You register it once; the apps need
only its address. Google tells the home who somebody is, and nothing else:
it asks for `openid email`, keeps no Google token, and reads nothing from the
account. Google learns that you signed in to this home, and when.

## Set it up

**1. Register your home at Google.** Open
<https://console.cloud.google.com/auth/clients>, signed in to Google.

- Choose or create a project. The first time, Google asks you to register the
  app: a name (people see it on the sign-in page), your address, and the
  audience. *External* works for any account. The logo and links can stay
  empty.
- *Create client* → type **Web application**.
- Under *Authorized redirect URIs*, add the addresses this prints:

```bash
mirrorself auth google status
```

  It prints the one for `server.public_url`, when that is set, and the one for
  this computer. They must match to the letter. To use
  `http://localhost:12500` as well, add that one too: Google treats it as
  another address.
- Copy the client id and the **client secret. Google shows the secret only
  now**; if it is lost, add a new one to the same client.

Nothing has to be verified by Google, and nobody has to be listed as a test
user, as long as an app asks for no more than name and address, which is the
case here.

**2. Tell the home.** In `mirrorself.toml`:

```toml
[auth.google]
client_id = "1234567890-abc.apps.googleusercontent.com"
allowed_emails = ["you@example.com"]
```

Then store the secret. It is sealed under the vault key in
`auth-secrets.json`, never in the configuration:

```bash
mirrorself auth google set-secret
```

**3. Restart `mirrorself serve`.** The sign-in page now offers *Continue with
Google*. The API token keeps working.

The home calls Google's token endpoint with the system's `curl`, so that must
be installed where `serve` runs.

**On a server, set `server.client_ip_header` too**
([public-access.md](public-access.md)). With it, one visitor gets at most ten
questions to Google a minute. Without it every visitor looks the same, and
one who keeps sending made-up codes can hold up everybody's Google sign-in.
The API token works whatever they do.

### With the service file in `deploy/vps`

`mirrorself.service` lets the process reach this machine and nothing else, so
that even a bug could not send the vault anywhere. Google is somewhere else:
as it is, every sign-in there ends in *Google did not confirm the sign-in*.
Do not remove the `IPAddress` lines; open one way out with a small proxy on
the same machine that connects to Google's token endpoint only. With
`tinyproxy`, in `/etc/tinyproxy/tinyproxy.conf`:

```text
User tinyproxy
Group tinyproxy
Listen 127.0.0.1
Port 8888
Allow 127.0.0.1
ConnectPort 443
Filter "/etc/tinyproxy/allowed-hosts"
FilterDefaultDeny Yes
```

`/etc/tinyproxy/allowed-hosts` holds one line:

```text
^oauth2\.googleapis\.com$
```

and `systemctl edit mirrorself` tells the home to use it:

```text
[Service]
Environment=HTTPS_PROXY=http://127.0.0.1:8888
```

Restart both, and check that only the first of these gets an answer:

```bash
curl -sS -x http://127.0.0.1:8888 https://oauth2.googleapis.com/ -o /dev/null -w '%{http_code}\n'
```

```bash
curl -sS -x http://127.0.0.1:8888 https://example.com/ -o /dev/null -w '%{http_code}\n'
```

The home was tried with such a proxy on a Mac. The `tinyproxy` settings follow
its manual and have not been tried on a server.

## Who gets in

- Exactly the addresses in `allowed_emails`. There are no patterns: a whole
  domain cannot be let in. An empty list lets nobody in.
- Whoever gets in can do what the API token can: read everything, upload,
  decide reviews, and end other sessions. There are no lesser roles yet.
- The first sign-in with an address ties it to that Google account. If the
  address later belongs to another account, it is refused. To start over,
  stop the server and remove the address under `accounts` in
  `sessions.json`.
- Taking an address off the list and restarting ends its sessions for good.
  Until the restart they still work; `mirrorself auth sessions` marks them,
  and `auth revoke` ends them at once.

## Sessions

A device that signed in holds a session of this home. It ends after 30 days
without use (`[auth] session_days`), when the device signs out, or when you
end it, under *Account* in the console and the apps or here:

```bash
mirrorself auth sessions
```

```bash
mirrorself auth revoke 444621fe05bf
```

`revoke --all` signs everybody out. A running server obeys at the next
request.

**If a phone is lost,** do two things. End its session here. Then sign the
phone out of your Google account
(<https://myaccount.google.com/device-activity>) or erase it: whoever can
unlock it could otherwise sign in again, because its browser is still signed
in to Google.

`sessions.json` holds the SHA-256 of each token, not the token. The audit log
shows a session as `google-session-<id>`, a sign-in as `sign_in`, and an
account that was turned away as `google:<address>`, denied.

## When it does not work

| | |
|---|---|
| Google says `redirect_uri_mismatch` | The address you opened is not among the client's redirect URIs, or Google has not taken the change over yet (minutes, at times hours) |
| *Google did not confirm the sign-in* | `mirrorself serve` printed why: a wrong client secret (`invalid_client`), no way to reach Google (on a server, see [above](#with-the-service-file-in-deployvps)), too many tries at once, or a clock that is off by more than two minutes |
| *This Google account may not sign in* | The address is not in `allowed_emails`, or `serve` was not restarted after adding it |
| `unknown_address` | The home is reached at a name it does not know. Set `server.public_url` to that `https://` address |
| No Google button | `serve` prints what is missing at start; `mirrorself auth google status` shows it too |
| It worked half a year ago | Google deletes clients that nobody used for six months. It can be restored for 30 days |

## How it is kept safe

- The code that comes back to an app is worth nothing by itself. It must be
  traded with a secret that never left the app (PKCE), once, within two
  minutes. Another app that claims the `app.mirrorself` link gets a code it
  cannot use, unless it started the sign-in itself: that is why the page asks
  whether you did.
- A cookie ties the trip to Google to one browser: a link to Google that
  somebody sends you ends nowhere. They can send you to the first step
  instead, and then the last page asks about a sign-in that you did not
  start. What you confirm there goes to the MirrorSelf app on your own
  device, never to them, unless they have an app there too. The name of the
  device on that page is written by whoever started the sign-in.
- Nothing is kept for a browser that is on its way to Google: what the home
  needs when it returns is sealed in that browser's cookie. So strangers who
  start sign-ins cannot push yours out. Google is asked four questions at a
  time.
- The address people are sent back to is fixed in the program. The address
  Google returns to is the public one or this computer's, never whatever name
  a request carries.
- The ID token comes straight from Google over TLS in answer to the home's
  own request, and its issuer, client, nonce, times and verified address are
  checked. A token sent in by anybody else is never accepted.
- None of it works on the LAN upload address (`server.lan_addr`), which is
  plain HTTP.
