#!/bin/sh
# Builds the macOS release on this Mac: the universal (Apple silicon + Intel)
# Lexpad.app and .dmg against production, checks it, runs the placement smoke
# test, and prints the .dmg's SHA-256 for the landing's downloads page. The landing then serves it from
# R2: after the GitHub Release exists, run scripts/desktop-mirror.py <tag> in lexpad_landing (README, Release step 4).
#
#   scripts/release-mac.sh
#   LEXPAD_SKIP_SMOKE=1 scripts/release-mac.sh    everything but the placement
#     smoke test, which opens windows on this Mac's screen: for a build made
#     while somebody else is using the Mac. The release notes then say the
#     smoke test is still to run (CI runs it on Windows for every build).
#   LEXPAD_PLAYER_TEST=1 scripts/release-mac.sh   the player test build: "Lexpad
#     Player Test.app" (app.lexpad.desktop.playertest, feature player-test,
#     src-tauri/tauri.playertest.conf.json), installed beside Lexpad and never
#     published (README, "A player test build")
#
# macOS is built here and not in CI because a macOS runner is billed at ten
# times a Linux minute on this private repository: one CI release build was
# about 70 billed minutes. CI builds the Windows installers on a tag (see
# README, "Release"); this script is the macOS half.
#
# What it checks, in place of CI's "install and start" (which would collide
# with the copy of Lexpad installed and running on this Mac: the second
# launch hands over to the first and exits, and a start may register its own
# path as the login item):
# - the .dmg mounts and holds Lexpad.app, and its binary has both
#   architectures;
# - the placement smoke test (`--features smoke-test`, never shipped): it
#   opens the popup all over every monitor and the panel from the icon, and
#   fails unless every window stays inside its monitor's work area. It uses
#   its own settings folder and no credential store, and runs beside an
#   installed copy.
set -eu

cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

# Production only: a release built against a local stack would ship it.
if [ -n "${LEXPAD_API_ORIGIN:-}" ] || [ -n "${LEXPAD_APP_ORIGIN:-}" ]; then
  echo "release-mac: unset LEXPAD_API_ORIGIN and LEXPAD_APP_ORIGIN; a release talks to production" >&2
  exit 1
fi

# A release is a committed state, so the .dmg says exactly what it carries.
if [ -n "$(git status --porcelain)" ]; then
  echo "release-mac: the working tree has changes; commit or stash them first" >&2
  exit 1
fi

version=$(node -p "require('./package.json').version")
commit=$(git rev-parse --short HEAD)
if ! git describe --exact-match --tags HEAD >/dev/null 2>&1; then
  echo "release-mac: note: HEAD ($commit) has no tag; the release flow tags v$version first"
fi

rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
pnpm install --frozen-lockfile

# Signing. The release identity is Lexpad's Developer ID,
# "Developer ID Application: Reza Pirighadim (6Z95MR26LZ)" (Apple team
# 6Z95MR26LZ), and the build is then notarized and stapled, so Gatekeeper
# opens it without a warning. Its key lives only in the dedicated keychain
# ~/Library/Keychains/lexpad-signing.keychain-db (made by
# scripts/make-developer-id-csr.sh), unlocked here with the password kept in
# the login keychain; it never leaves this Mac.
#
# Fallback: while that certificate is not in the keychain, the release is
# signed with the self-signed "Lexpad Local Signing" in the same keychain, as
# 0.3.3 to 0.3.5 were, and is not notarized (README, "macOS signing").
#
# Changing identity changes the app's designated requirement, so macOS drops
# the Accessibility grant on the first Developer ID build, once, for everyone;
# the app's "Lexpad was updated, and macOS no longer applies the permission"
# hint covers it (src/lib/accessibility.ts).
#
# APPLE_SIGNING_IDENTITY, when set, wins over both (it must be in a keychain
# on the search list). LEXPAD_SKIP_NOTARIZE=1 builds a Developer ID release
# without notarizing it, for a local check only; never publish one.
developer_id="Developer ID Application: Reza Pirighadim (6Z95MR26LZ)"
local_identity="Lexpad Local Signing"
signing_keychain="$HOME/Library/Keychains/lexpad-signing.keychain-db"
[ -f "$signing_keychain" ] || {
  echo "release-mac: $signing_keychain is missing; make it once (README, \"macOS signing\")" >&2
  exit 1
}
keychain_password=$(security find-generic-password -a "$USER" -s "$local_identity keychain" -w) || {
  echo "release-mac: the signing keychain's password is not in the login keychain (README, \"macOS signing\")" >&2
  exit 1
}
security unlock-keychain -p "$keychain_password" "$signing_keychain"
unset keychain_password
case "$(security list-keychains -d user)" in
  *lexpad-signing.keychain-db*) ;;
  *) echo "release-mac: add $signing_keychain to the keychain search list (README, \"macOS signing\")" >&2; exit 1 ;;
esac
if [ -z "${APPLE_SIGNING_IDENTITY:-}" ]; then
  if security find-identity -v -p codesigning "$signing_keychain" | grep -q "\"$developer_id\""; then
    export APPLE_SIGNING_IDENTITY="$developer_id"
  else
    echo "release-mac: WARNING: \"$developer_id\" is not in $signing_keychain." >&2
    echo "release-mac: falling back to the self-signed \"$local_identity\": NOT notarized, Gatekeeper will warn." >&2
    echo "release-mac: to fix, run scripts/make-developer-id-csr.sh and import the certificate (README, \"macOS signing\")." >&2
    security find-identity -p codesigning "$signing_keychain" | grep -q "\"$local_identity\"" || {
      echo "release-mac: no \"$local_identity\" in $signing_keychain either" >&2
      exit 1
    }
    export APPLE_SIGNING_IDENTITY="$local_identity"
  fi
fi
case "$APPLE_SIGNING_IDENTITY" in
  "Developer ID Application:"*) notarize=1 ;;
  *) notarize=0 ;;
esac
[ "${LEXPAD_SKIP_NOTARIZE:-}" = 1 ] && notarize=0

# Notarization uses the App Store Connect API key (never committed; this
# repository is public): ASC_KEY_ID, ASC_ISSUER_ID, ASC_KEY_PATH, read from
# ~/.appstoreconnect/lexpad.env when not already set. It is checked before the
# long build so a missing key fails in seconds.
if [ "$notarize" = 1 ]; then
  if [ -z "${ASC_KEY_ID:-}" ] && [ -f "$HOME/.appstoreconnect/lexpad.env" ]; then
    set -a
    # shellcheck disable=SC1091
    . "$HOME/.appstoreconnect/lexpad.env"
    set +a
  fi
  : "${ASC_KEY_ID:?release-mac: set ASC_KEY_ID (or ~/.appstoreconnect/lexpad.env) to notarize}"
  : "${ASC_ISSUER_ID:?release-mac: set ASC_ISSUER_ID to notarize}"
  ASC_KEY_PATH=${ASC_KEY_PATH:-$HOME/.appstoreconnect/private_keys/AuthKey_${ASC_KEY_ID}.p8}
  [ -f "$ASC_KEY_PATH" ] || { echo "release-mac: no API key file at $ASC_KEY_PATH" >&2; exit 1; }
fi
# tauri build notarizes by itself when it sees Apple credentials; this
# script notarizes and staples the app and then the .dmg (below), so tauri
# must not see them.
unset APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH APPLE_ID APPLE_PASSWORD
# The player test build: the same pipeline with an overlay config (its own
# name, identifier, icon and Info.plist) and the player-test feature.
tauri_args=""
features=""
conf=./src-tauri/tauri.conf.json
if [ "${LEXPAD_PLAYER_TEST:-}" = 1 ]; then
  conf=./src-tauri/tauri.playertest.conf.json
  tauri_args="--config src-tauri/tauri.playertest.conf.json --features player-test"
  features=",player-test"
fi
identifier=$(node -p "require('$conf').identifier")
product=$(node -p "require('$conf').productName")

echo "release-mac: building $product $version ($commit), universal, production"
# shellcheck disable=SC2086
pnpm tauri build --target universal-apple-darwin $tauri_args

bundle=src-tauri/target/universal-apple-darwin/release/bundle
dmg="$bundle/dmg/${product}_${version}_universal.dmg"
[ -f "$dmg" ] || { echo "release-mac: $dmg was not made" >&2; exit 1; }

echo "release-mac: checking the .dmg"
mnt=$(mktemp -d)
hdiutil attach "$dmg" -nobrowse -readonly -mountpoint "$mnt" >/dev/null
trap 'hdiutil detach "$mnt" >/dev/null 2>&1 || true' EXIT
app="$mnt/$product.app"
[ -d "$app" ] || { echo "release-mac: $product.app is not in the .dmg" >&2; exit 1; }
archs=$(lipo -archs "$app/Contents/MacOS/lexpad-desktop")
case "$archs" in
  *x86_64*arm64* | *arm64*x86_64*) echo "release-mac: binary architectures: $archs" ;;
  *) echo "release-mac: expected x86_64 and arm64, got: $archs" >&2; exit 1 ;;
esac
# Signed with the one stable identity, deep and strict, hardened runtime.
codesign --verify --deep --strict "$app" || { echo "release-mac: the signature does not verify" >&2; exit 1; }
sig=$(codesign -dv --verbose=4 "$app" 2>&1)
echo "$sig" | grep -q "^Identifier=$identifier\$" || { echo "release-mac: not signed as $identifier" >&2; exit 1; }
echo "$sig" | grep -q "^Authority=$APPLE_SIGNING_IDENTITY\$" || { echo "release-mac: not signed by $APPLE_SIGNING_IDENTITY" >&2; exit 1; }
echo "$sig" | grep -q "flags=0x10000(runtime)" || { echo "release-mac: no hardened runtime" >&2; exit 1; }
# The hardened runtime keeps the microphone closed unless the signature
# carries this entitlement (src-tauri/Lexpad.entitlements): without it the
# Player's Say it back fails before macOS even asks the learner.
ents=$(mktemp -t lexpad-ents)
codesign -d --entitlements - --xml "$app" >"$ents" 2>/dev/null || true
[ "$(/usr/libexec/PlistBuddy -c 'Print :com.apple.security.device.audio-input' "$ents" 2>/dev/null)" = true ] || {
  rm -f "$ents"
  echo "release-mac: the signed app lacks com.apple.security.device.audio-input" >&2
  exit 1
}
rm -f "$ents"
if [ "$notarize" = 1 ]; then
  # Notarization refuses a signature without Apple's secure timestamp.
  echo "$sig" | grep -q "^Timestamp=" || { echo "release-mac: no secure timestamp on the signature" >&2; exit 1; }
fi
requirement=$(codesign -d -r- "$app" 2>&1 | sed -n 's/^designated => //p')
case "$requirement" in
  "identifier \"$identifier\" and "*certificate*) echo "release-mac: designated requirement: $requirement" ;;
  *) echo "release-mac: unexpected designated requirement: $requirement" >&2; exit 1 ;;
esac
# Signing in comes back as lexpad://auth/callback (auth.rs): the scheme must be
# registered, or the browser's answer never reaches Lexpad.
if [ "${LEXPAD_PLAYER_TEST:-}" != 1 ]; then
  [ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleURLTypes:0:CFBundleURLSchemes:0' "$app/Contents/Info.plist")" = lexpad ] || {
    echo "release-mac: the lexpad URL scheme is not registered" >&2
    exit 1
  }
fi
plist_version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Contents/Info.plist")
[ "$plist_version" = "$version" ] || { echo "release-mac: app says $plist_version, package.json says $version" >&2; exit 1; }
hdiutil detach "$mnt" >/dev/null
trap - EXIT

# Notarize and staple twice (Gatekeeper, 9 Nov 2026): first Lexpad.app, so
# the app keeps its own ticket once it is copied to Applications (with only
# the .dmg stapled, the app had none, macOS had to reach Apple at its first
# open, and where that failed it asked for "Open Anyway"); then the .dmg that
# carries the stapled app. scripts/check-mac-dmg.sh then checks the result as
# Gatekeeper will, and any failure stops the release.
notarize_file() {
  file=$1
  report="$bundle/notarytool-$(basename "$file").json"
  echo "release-mac: notarizing $(basename "$file") (this waits for Apple, usually a few minutes)"
  xcrun notarytool submit "$file" --key "$ASC_KEY_PATH" --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID" --wait \
    --output-format json >"$report" || {
    echo "release-mac: notarytool failed; see $report" >&2
    exit 1
  }
  status=$(node -p "require('./$report').status")
  if [ "$status" != Accepted ]; then
    id=$(node -p "require('./$report').id")
    echo "release-mac: notarization $status; the log says why:" >&2
    xcrun notarytool log "$id" --key "$ASC_KEY_PATH" --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID" >&2 || true
    exit 1
  fi
}
if [ "$notarize" = 1 ]; then
  built_app="$bundle/macos/$product.app"
  [ -d "$built_app" ] || { echo "release-mac: $built_app is missing" >&2; exit 1; }
  # The app the bundler put in the .dmg is this one, byte for byte signed.
  cd_built=$(codesign -dv --verbose=4 "$built_app" 2>&1 | sed -n 's/^CDHash=//p')
  [ "$cd_built" = "$(echo "$sig" | sed -n 's/^CDHash=//p')" ] || {
    echo "release-mac: the app in the .dmg is not $built_app" >&2
    exit 1
  }
  work=$(mktemp -d)
  ditto -c -k --keepParent "$built_app" "$work/app.zip"
  notarize_file "$work/app.zip"
  xcrun stapler staple "$built_app"
  xcrun stapler validate "$built_app"

  # The stapled app goes back into the bundler's .dmg (its window layout kept).
  hdiutil convert "$dmg" -format UDRW -o "$work/rw.dmg" >/dev/null
  rwmnt="$work/mnt"
  mkdir "$rwmnt"
  hdiutil attach "$work/rw.dmg" -nobrowse -noautoopen -mountpoint "$rwmnt" >/dev/null
  rm -rf "${rwmnt:?}/$product.app"
  ditto "$built_app" "$rwmnt/$product.app"
  sync
  hdiutil detach "$rwmnt" >/dev/null
  rm -f "$dmg"
  hdiutil convert "$work/rw.dmg" -format UDZO -imagekey zlib-level=9 -o "$dmg" >/dev/null
  rm -rf "$work"

  # Gatekeeper assesses a downloaded .dmg by its own signature.
  codesign --sign "$APPLE_SIGNING_IDENTITY" --timestamp "$dmg"
  notarize_file "$dmg"
  xcrun stapler staple "$dmg"
  xcrun stapler validate "$dmg"
  scripts/check-mac-dmg.sh "$dmg" || {
    echo "release-mac: the .dmg fails the Gatekeeper checks above; do not publish it" >&2
    exit 1
  }
  echo "release-mac: app and .dmg notarized and stapled, Gatekeeper checks pass"
fi

# After the .dmg is made: this build writes the arm64 binary of the same
# target folder, which the universal app was assembled from.
smoke=ran
if [ "${LEXPAD_SKIP_SMOKE:-}" = 1 ]; then
  smoke=skipped
  echo "release-mac: placement smoke test SKIPPED (LEXPAD_SKIP_SMOKE=1): it opens windows on this screen"
else
  echo "release-mac: placement smoke test"
  host=$(uname -m)
  [ "$host" = arm64 ] && smoke_target=aarch64-apple-darwin || smoke_target=x86_64-apple-darwin
  pnpm tauri build --no-bundle --features "smoke-test$features" --target "$smoke_target"
  smoke_out=$(mktemp)
  set +e
  "src-tauri/target/$smoke_target/release/lexpad-desktop" --smoke-test >"$smoke_out" 2>&1
  code=$?
  set -e
  tail -n 5 "$smoke_out"
  if [ "$code" -ne 0 ] || ! grep -q '^SMOKE failures 0' "$smoke_out"; then
    echo "release-mac: smoke test failed (exit $code); full output in $smoke_out" >&2
    exit 1
  fi
fi

# The smoke build replaced the arm64 half the universal app was built from;
# the .dmg itself is untouched, and its checksum is what gets published.
sha=$(shasum -a 256 "$dmg" | cut -d' ' -f1)
size=$(stat -f %z "$dmg")
echo
echo "release-mac: done"
echo "  file    $dmg"
echo "  version $version ($commit)"
echo "  bytes   $size"
echo "  sha256  $sha"
echo "  signed  $APPLE_SIGNING_IDENTITY ($requirement)"
echo "  smoke   $smoke"
if [ "$notarize" = 1 ]; then
  echo "  notarized and stapled"
else
  echo "  NOT notarized (Gatekeeper warns on first open)"
fi
