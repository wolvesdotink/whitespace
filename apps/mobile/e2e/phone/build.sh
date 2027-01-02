#!/usr/bin/env bash
# build.sh android|ios <out-dir>: the app for the flows, app.apk for the
# emulator's CPU or Whitespace.app for the simulator of a Mac with Apple
# silicon, and for the hub of hub.json. Both are release builds, which need no
# Metro. Android's is signed with the key of Expo's template, which everybody
# has, and that of iOS with no key at all.
# Needs what scripts/release.sh needs for the system, DATABASE_URL, and the test
# hub that WS_TEST_HUB_BIN names. It makes apps/mobile/android or ios anew.
set -euo pipefail
system=$1
out=$(cd "$2" && pwd -P)
cd "$(dirname "$0")/../.."
setting() { node -p "require('./e2e/phone/hub.json').$1"; }

# The hub says its key as it starts, and stops as its input ends.
key=$(WS_TEST_HUB_ROOT_SEED=$(setting seed) "$WS_TEST_HUB_BIN" </dev/null |
  node -p 'JSON.parse(fs.readFileSync(0, "utf8")).hub_root_key')
export EXPO_PUBLIC_HUB_ROOT_KEY=$key
EXPO_PUBLIC_HUB_URL="http://127.0.0.1:$(setting port)"
EXPO_PUBLIC_WEB_APP_URL=$(setting web)
export EXPO_PUBLIC_WEB_APP_URL WS_WEB_APP_URL=$EXPO_PUBLIC_WEB_APP_URL
export EXPO_PUBLIC_HUB_URL EXPO_PUBLIC_MESSAGES=on EXPO_PUBLIC_RECORDINGS=on EXPO_PUBLIC_VIDEO_STORIES=on EXPO_NO_TELEMETRY=1

ANDROID_TARGETS=x86_64-linux-android IOS_TARGETS=aarch64-apple-ios-sim scripts/build-native.sh "$system"
# Prebuild writes into package.json.
kept=$(mktemp)
cp package.json "$kept"
pnpm exec expo prebuild --platform "$system" --clean --no-install
cp "$kept" package.json
rm "$kept"
cd "$system"

if [ "$system" = ios ]; then
  pod install
  built=$(mktemp -d)
  # Signed ad hoc, which asks for no account. Without any signature the build
  # leaves out the entitlements, and the simulator's Keychain then refuses the
  # app's keys.
  xcodebuild build -workspace Whitespace.xcworkspace -scheme Whitespace -configuration Release \
    -sdk iphonesimulator -destination 'generic/platform=iOS Simulator' -derivedDataPath "$built" \
    ARCHS=arm64 ONLY_ACTIVE_ARCH=NO CODE_SIGN_IDENTITY=- >"$out/xcodebuild.log" 2>&1 || {
    grep -E 'error:|BUILD FAILED' "$out/xcodebuild.log" | head -100
    tail -n 50 "$out/xcodebuild.log"
    exit 1
  }
  rm -rf "$out/Whitespace.app"
  mv "$built/Build/Products/Release-iphonesimulator/Whitespace.app" "$out/"
  rm -rf "$built"
  exit
fi

if [ -n "${GRADLE_SHA256:-}" ]; then
  printf '\ndistributionSha256Sum=%s\n' "$GRADLE_SHA256" >>gradle/wrapper/gradle-wrapper.properties
fi
# As in scripts/release.sh.
echo 'android { lint { disable "ExtraTranslation" } }' >>app/build.gradle
build() {
  ./gradlew assembleRelease --no-daemon --parallel --build-cache -PreactNativeArchitectures=x86_64
}
# A second time, as Maven Central at times refuses a download (429). Gradle
# keeps what it has, so a mistake in the code fails again soon.
build || build
cp app/build/outputs/apk/release/app-release.apk "$out/app.apk"
