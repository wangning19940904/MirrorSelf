# MirrorSelf for Android

Opens your own MirrorSelf home on a phone or a tablet: overview, timeline,
metrics, money, labs, review, files, search and the audit log. It talks to the
home's REST API and to nothing else. What the app and the home agree on is in
[`docs/apps-plan.md`](../../docs/apps-plan.md).

Kotlin and Jetpack Compose, Android 8.0 (API 26) and later. No Google
sign-in library, no Play Services, no analytics.

## Build

You need JDK 17 or later and the Android SDK with platform 37. Name the SDK in
`ANDROID_HOME`, or in `local.properties` (`sdk.dir=…`, not committed). The
Gradle wrapper fetches everything else.

```bash
cd apps/android
./gradlew assembleDebug
```

The app is then in `app/build/outputs/apk/debug/app-debug.apk`.

## Run it on a made-up home

[`tools/apps/dev-home.sh`](../../tools/apps/dev-home.sh) serves a throwaway home
with synthetic data and a stand-in for Google. From the repository root:

```bash
cargo build
```

```bash
tools/apps/dev-home.sh /tmp/ms-dev-home 12511
```

It prints the address and where the API token is. Let the emulator reach both
ports under the computer's own address, then install the app:

```bash
adb -s emulator-5554 reverse tcp:12511 tcp:12511
```

```bash
adb -s emulator-5554 reverse tcp:12521 tcp:12521
```

```bash
adb -s emulator-5554 install -r apps/android/app/build/outputs/apk/debug/app-debug.apk
```

In the app, enter `127.0.0.1:12511`. At the stand-in for Google,
`owner@example.com` may sign in and `stranger@example.com` may not. A debug
build also accepts `http://10.0.2.2:<port>`, the emulator's name for the
computer, but only with the API token: Google sign-in returns to the address
the home knows itself by.

With more than one device connected, always name yours with `-s`.

## Test

```bash
./gradlew testDebugUnitTest lintDebug
```

covers addresses, PKCE and `state`, what comes back from the browser, the token
answer and its errors, API errors, numbers and lab values, and chart scales.
The sign-in tests run against a small stand-in home inside the test.

```bash
ANDROID_SERIAL=emulator-5554 ./gradlew connectedDebugAndroidTest
```

covers what only a device can show: the Keystore encryption, what the installed
app is allowed to do (plain HTTP, backups, permissions, the sign-in address),
and a review item. Without `ANDROID_SERIAL` Gradle installs on **every**
connected device. It also removes the app afterwards, and its sign-in with it.

## Where things are

| | |
|---|---|
| `core/` | Rules without Android: addresses, PKCE, the sign-in answer, JSON, formats, chart scales |
| `data/` | The HTTP client, the encrypted files, who is signed in |
| `ui/` | One file per section, `Shell.kt` around them, `Pieces.kt` and `Chart.kt` shared |
| `MainActivity` | The app |
| `SignInReturnActivity` | Receives `app.mirrorself:/signed-in` from the browser |
| `ShareActivity` | Receives files shared from other apps, and asks before it sends them |

## What it keeps, and what it does not

- **The sign-in** is in two files that Android never backs up, encrypted with a
  key that cannot leave the Android Keystore: the home with its token, and a
  sign-in that is still in the browser. The second makes it possible to finish
  if Android stops the app meanwhile. It counts for 30 minutes.
- **Nothing from the API** is written to the phone, except a file you save. The
  HTTP cache is off, redirects are not followed, and there is no web view.
- **The list of recent apps** keeps no picture of the app once you have left it.
  Before Android 13 this also rules out screenshots.
- **Plain HTTP** is refused except to the phone itself, by the app and again by
  Android (`network_security_config.xml`). For a home on another machine use
  HTTPS; see [`docs/public-access.md`](../../docs/public-access.md).
- **Lab values** are shown as the report prints them (4.20, not 4.2). One
  without printed text, such as a corrected value, is never rounded and has a
  point in every language. Flags and ranges are the report's own.
- **Text from files** is shown as plain text, never as links or formatting.

### Photos

Android's photo picker (*Add photos*) hands the app a copy without the place the
photo was taken and with another file name. *Add files* sends a file exactly as
it is. If the place matters, or the same photo is already in your home, use
*Add files*.

## A signed release

```bash
./gradlew assembleRelease
```

builds `app/build/outputs/apk/release/app-release-unsigned.apk`, shrunk and
without the emulator's address. Before it can be given to anyone it still needs:

1. **A signing key**, made once with `keytool` and kept outside the repository
   with a backup: an app signed with another key cannot update this one. Sign
   with `apksigner`, or add a `signingConfigs` block that reads the key's place
   and passwords from the environment. Never commit either.
2. **A higher `versionCode`** for every release, and `versionName` to match.
3. **For Google Play**: an app bundle (`bundleRelease`), a privacy policy and
   the data safety form.
4. **`targetSdk` 37** when Play asks for it. Android then wants a permission
   before an app may reach the local network, so the app needs a screen that
   asks for it.

## Not there yet

- English only.
- An upload stops if Android stops the app; it does not carry on in the
  background. A large Health export is better sent from a computer.
- Proposals from agents are in the web console only.
