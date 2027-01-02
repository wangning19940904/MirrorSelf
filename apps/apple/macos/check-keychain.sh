#!/bin/bash
# Checks that the Keychain works for an ad hoc signed app, also when the item
# was left by an earlier build. Builds the app's TokenStore as two programs
# with different signatures and lets each work on what the other saved.
#
# It uses your login keychain, under a service name of its own and with made-up
# values, asks for nothing and leaves nothing behind.
set -euo pipefail
cd "$(dirname "$0")"
kit=../Kit/Sources/MirrorSelfKit
work=$(mktemp -d)
trap '"$work/one" forget-all >/dev/null 2>&1 || true; rm -rf "$work"' EXIT

for build in one two; do
  mkdir "$work/src-$build"
  cat > "$work/src-$build/main.swift" <<SWIFT
import Foundation
import Security

// A prompt would mean that the item is not this build's: an error here.
SecKeychainSetUserInteractionAllowed(false)
let store = KeychainTokenStore(service: "app.mirrorself.check-keychain")
let arguments = CommandLine.arguments
func home() throws -> HomeAddress { try HomeAddress("http://127.0.0.1:\(arguments[2])") }
do {
    switch arguments[1] {
    case "save": try store.save("made-up-by-$build", for: home()); print("saved")
    case "read": print(try store.token(for: home()) ?? "nothing")
    case "forget": try store.forget(home()); print("forgotten")
    default: try store.forgetAll(); print("forgotten")
    }
} catch {
    print("refused")
}
SWIFT
  (
    swiftc -suppress-warnings "$work/src-$build/main.swift" "$kit/TokenStore.swift" "$kit/HomeAddress.swift" -o "$work/$build"
    codesign --force --sign - --identifier app.mirrorself.check-keychain "$work/$build" 2>/dev/null
  ) &
done
wait

failed=0
expect() { # what it should say, then the program and its arguments
  local want=$1 got; shift
  got=$("$work/$1" "${@:2}")
  if [ "$got" = "$want" ]; then echo "ok    build $*: $got"; else echo "FAIL  build $*: $got, not $want"; failed=1; fi
}

expect nothing one read 1
expect saved one save 1
expect made-up-by-one one read 1
expect nothing one read 2
# After a rebuild: no access to the old item, but signing in again works.
expect refused two read 1
expect saved two save 1
expect made-up-by-two two read 1
# Signing out removes the item, whoever made it.
expect forgotten one forget 1
expect nothing two read 1
expect saved one save 1
expect saved two save 2
expect forgotten two forget-all
expect nothing one read 1
expect nothing two read 2
exit $failed
