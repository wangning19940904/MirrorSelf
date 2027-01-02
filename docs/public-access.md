# Reach your home over the internet

MirrorSelf listens on loopback and has no TLS of its own. To reach it from
outside, put something in front of it on the same machine that has, and a
second sign-in if you want one. This page uses a Cloudflare Tunnel with Cloudflare Access; any
reverse proxy with TLS and a sign-in works the same way. If only your own
devices need it, a private network such as Tailscale is simpler and exposes
nothing.

```text
browser ── HTTPS ──> Cloudflare (sign-in) ── tunnel ──> cloudflared ──> 127.0.0.1:12500
                                                        (checks the sign-in again)
```

A visitor passes two locks: the Access sign-in, then MirrorSelf's own, with
[Google](google-sign-in.md) or the API token. No port is opened on the
server.

**What it means to keep a home on a server.** The vault is encrypted, but the
key (`vault.key`) has to be on the same machine for MirrorSelf to read it, so
whoever has root there can read everything. Traffic is decrypted at
Cloudflare on its way. Keep a copy of the whole home somewhere else: without
`vault.key` a copy of the vault is useless.

**Linux has no OCR provider.** Files, notes, bills and Health exports work;
text in screenshots and scans, and checkup reports, are not read there. They
are kept, and a home that is opened on a Mac reads them.

**A small server is slow with a big Health export.** On a 3-core, 2 GB VPS, two
years of synthetic Apple Health data took 67 seconds to process, and each
file added afterwards about 13; other requests wait meanwhile. Cloudflare
gives up on an answer after about 100 seconds. The browser then shows an
error although the file was stored. Import such a file over SSH instead,
with `mirrorself` stopped.

## Settings

```toml
[server]
addr = "127.0.0.1:12500"
public_url = "https://mirrorself.example.com"
client_ip_header = "cf-connecting-ip"
upload_max_bytes = 67108864
```

| Setting | What it does |
|---|---|
| `public_url` | Answers requests for that host name and loopback names only (421 otherwise), tells browsers to stay on HTTPS, and makes `serve` refuse any address but loopback |
| `client_ip_header` | The header in which the proxy names the visitor. The audit log then shows `bearer-token@203.0.113.7`. The limits on wrong tokens and on [Google sign-in](google-sign-in.md) count per visitor only with it. Refused without `public_url`, because without a proxy anyone could send it |
| `pairing` | `false`: no phone can pair at this address with a code; phones sign in instead. `lan_addr` still pairs |
| `upload_max_bytes` | A file is held in memory while it is stored. Cloudflare's own limit is 100 MB on the free plan |

Wrong tokens are written to the audit log as `sign_in`, `denied`, with the
address they came from; after 10 a minute from one visitor the answer is 429.
The right token is always accepted.

## Set it up

Build for the server. From a Mac, `cargo-zigbuild` cross-compiles; the
`vendored-openssl` feature links libcrypto into the binary, so the server
needs none, and a libcrypto fix needs a rebuild:

```bash
cargo zigbuild --release --locked -p mirrorself-cli --features vendored-openssl --target x86_64-unknown-linux-gnu.2.34
```

On the server, as root, with the binary and `deploy/vps/` copied over:

```bash
useradd --system --home-dir /var/lib/mirrorself --shell /usr/sbin/nologin mirrorself
install -D -m 0755 mirrorself /opt/mirrorself/bin/mirrorself
install -d -m 0700 -o mirrorself -g mirrorself /var/lib/mirrorself
runuser -u mirrorself -- /opt/mirrorself/bin/mirrorself --home /var/lib/mirrorself/home init
install -m 0644 mirrorself.service mirrorself-tunnel.service /etc/systemd/system/
```

Add the settings above to `/var/lib/mirrorself/home/mirrorself.toml`. "Today"
follows the server's clock, often UTC: set your own zone with
`systemctl edit mirrorself` (`[Service]`, `Environment=TZ=Asia/Shanghai`). Then:

```bash
systemctl daemon-reload && systemctl enable --now mirrorself
```

**Access first, then the address.** In Cloudflare Zero Trust, add a
self-hosted application for the host name with a policy that allows only your
email address, and copy its audience (AUD) tag. Only then create the tunnel
and its DNS record:

```bash
cloudflared tunnel login
cloudflared tunnel create mirrorself
cloudflared tunnel route dns mirrorself mirrorself.example.com
```

Put the tunnel's credentials file at `/etc/mirrorself-tunnel/tunnel.json` and
`tunnel-config.example.yml`, filled in, at `/etc/mirrorself-tunnel/config.yml`
(both `root`, mode 0600), and start it:

```bash
systemctl enable --now mirrorself-tunnel
```

`cloudflared tunnel login` leaves a `cert.pem` that can change your zone's
DNS. It is not needed to run the tunnel: delete it from the server.

Check from another network, signed out: every path, `/v1/health` included,
must lead to the Access sign-in.

## The apps and Cloudflare Access

Access answers every request without its cookie with its own sign-in page. A
browser can pass it; the apps for Mac, iPhone and Android cannot, so behind
Access as set up above **they do not connect**. There are two ways to have
them:

- **A private network** such as Tailscale on the server and your devices.
  Access stays as it is, and only your devices reach the home. `public_url`
  must be the `https://` name the apps use, so a home serves either this name
  or the public one.
- **Let the apps' paths past Access.** The console at `/` stays behind it.

The second way removes a lock from the data: anybody can then send requests to
`/v1`, Cloudflare does not log them, and what keeps people out is MirrorSelf's
own check. That is a 256-bit token or a session started by an address in
`allowed_emails`. It would also be the **pairing code, which has eight
digits**: at ten tries a minute, somebody who keeps guessing has about one
chance in twenty a year of a session that can add files (not read any), and
meanwhile nobody else can pair. So turn pairing off. In this order:

1. Set up [Google sign-in](google-sign-in.md), with `client_ip_header`, and
   try it in the console.
2. Set `pairing = false` under `[server]` and restart `mirrorself`.
3. In `/etc/mirrorself-tunnel/config.yml`, add the rule for the apps' paths
   that `tunnel-config.example.yml` shows, above the one for the whole host
   name. Without it the tunnel refuses these requests, because they carry no
   Access token. Keep `access.required` in the other rule.
4. In Zero Trust, add a second self-hosted application for the same host name
   with the paths `/v1/*`, `/auth/*` and `/console.css`, and a policy with the
   action *Bypass* for everyone.
5. Check, signed out and from another network: `/` leads to the Access
   sign-in, `/v1/overview` answers 401, and this answers `pairing_off`:

```bash
curl -sS -X POST -d '{"code":"00000000"}' https://mirrorself.example.com/v1/pair
```

These steps follow Cloudflare's documentation and have not been tried on a
live tunnel.

## Use it

- **Sign in:** open the address, pass the Access sign-in, then continue with
  Google if it is set up, or paste the API token. Read it over SSH: `cat /var/lib/mirrorself/home/api.token`.
- **Add files:** Files → Add files, or the phone page at `/upload` with the
  pairing code from `journalctl -u mirrorself`.
- **Replace the token:** put a new one in `api.token` and restart
  `mirrorself`. The old one stops working at once.
- **Update:** replace the binary and restart `mirrorself`. Copy the home
  first: a newer version upgrades the index, and that cannot be undone.
- **Turn it off:** `systemctl disable --now mirrorself-tunnel`.
