# MirrorSelf for iPhone, iPad and Mac

Two thin apps over one Swift package. They show what the web console shows, in
the same order and words, and use nothing but the REST API. The plan and the
sign-in contract are in [docs/apps-plan.md](../../docs/apps-plan.md).

| Folder | What it is |
|---|---|
| `Kit/` | The shared package. `MirrorSelfKit`: API client, sign-in, token store, JSON and formatting, no UI. `MirrorSelfUI`: every screen |
| `ios/` | The iPhone and iPad app (iOS 17 or later), an Xcode project |
| `macos/` | The Mac app (macOS 14 or later), a Swift package and `build.sh` |
| `icon/` | The script that draws both app icons |

You need Xcode 16 or later. There are no other dependencies.

## The Mac app

```bash
apps/apple/macos/build.sh
open apps/apple/macos/build/MirrorSelf.app
```

`build.sh` builds the app and puts the `mirrorself` server inside it, signed ad
hoc for this Mac. It runs `cargo build --release` for the server unless
`MIRRORSELF_BIN` names a ready-made one.

The app opens a home in one of two ways (*File* menu):

- **Open Home…** (⌘O): a home on this Mac. The app uses the server that
  already listens on port 12500 if it serves this home, and otherwise starts
  one and stops it when it quits. The home is the folder chosen last, else
  `$MIRRORSELF_HOME`, else `~/.mirrorself`.
- **Open Home at Address…** (⌘L): a home somewhere else, with the same sign-in
  as on the phone.

## The iPhone and iPad app

Open `ios/MirrorSelf.xcodeproj` and run the `MirrorSelf` scheme in a simulator,
or:

```bash
cd apps/apple
xcodebuild -project ios/MirrorSelf.xcodeproj -scheme MirrorSelf \
  -destination 'platform=iOS Simulator,name=iPhone 17' -derivedDataPath ios/build build
```

The app asks for the address of a home. Addresses must be `https://`; plain
`http://` works only for `localhost`, `127.0.0.1` and `[::1]`, which in a
simulator is the Mac it runs on.

## Trying it on made-up data

Never develop against your own home. This serves a synthetic one on port 12521
and prints where its API token is:

```bash
tools/apps/dev-home.sh /tmp/ms-apps 12521
```

In the simulator, enter `http://127.0.0.1:12521`. For the Mac app, build a copy
with its own settings and Keychain items, so that it neither opens nor changes
what the real app has saved:

```bash
BUNDLE_ID=app.mirrorself.dev apps/apple/macos/build.sh
open -n apps/apple/macos/build/MirrorSelf.app \
  --env MIRRORSELF_HOME=/tmp/ms-apps/home --env MIRRORSELF_PORT=12521
```

| For development | What it does |
|---|---|
| `MIRRORSELF_PORT` | Mac: another port than 12500 for the home on this Mac |
| `MIRRORSELF_APPEARANCE` | Mac: `light` or `dark`, whatever the system uses |
| `-section labs` | iOS, debug builds: opens a section at launch (`xcrun simctl launch booted app.mirrorself.ios -section labs`) |

## Tests

```bash
swift test --package-path apps/apple/Kit
apps/apple/macos/check-keychain.sh
```

The unit tests cover what can go wrong without a screen: addresses, PKCE and
`state`, the answers of the sign-in page and of the token request, when a token
is kept and forgotten, that lab values and ranges are shown as printed, and
that no screen reads text from the API as Markdown. They run on the Mac and
need no server.

`check-keychain.sh` lets two ad hoc signed builds work on each other's Keychain
items. It puts a made-up item in your login keychain and removes it again.

CI runs on Linux and builds none of this.

## Where things are kept

- **The token** is in the Keychain, for this device only and not synced. The
  app's preferences hold the address of the home and nothing secret.
- **Nothing else is stored.** HTTP caches and cookies are off. On iOS, saving an
  original goes through a temporary file, which the app removes when the
  original is closed and again at the next launch.
- On iOS the content is covered in the app switcher.

A Mac app gets the better of the two Mac keychains only with a team's
signature. Signed ad hoc, as by `build.sh`, it uses the login keychain. That
one is encrypted with your login password and not synced by iCloud, but it is a
file that Time Machine backs up. macOS also takes a rebuilt app for another
one: after `build.sh` it asks for your password before the app may read the
token of the last build. Allow it, or deny it and sign in again.

## The icon

```bash
cd apps/apple && swift icon/draw-icon.swift
```

draws the console's logo into the iOS asset catalog and the Mac's `.icns`.
Commit what it writes.

## What a real device or distribution still needs

Nothing here is signed by a team, and nobody has run it on a device.

- **A device:** choose your team under *Signing & Capabilities*. If
  `app.mirrorself.ios` is taken, change the bundle id. The address of the home
  must be `https://` with a certificate the device trusts.
- **TestFlight or the App Store:** a paid developer account, a privacy policy,
  the privacy answers for health data and a privacy manifest. Review also needs
  a home it can sign in to.
- **The Mac app for other people:** a Developer ID signature with the hardened
  runtime for the app and for the server inside it, and notarization. Add a
  `keychain-access-groups` entitlement then: the app uses the data protection
  keychain by itself as soon as it may, and signs in once more. `build.sh`
  builds for the architecture of the Mac it runs on only.
