#!/usr/bin/env bash
# build-android.sh <out-dir>: the app for the flows, for the emulator's CPU and
# the hub of hub.json: a release build, which needs no Metro, but signed with
# the key of Expo's template, which everybody has.
# Needs what scripts/release.sh needs for Android, DATABASE_URL, and the test
# hub that WS_TEST_HUB_BIN names. It makes apps/mobile/android anew.
set -euo pipefail
out=$(cd "$1" && pwd -P)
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

ANDROID_TARGETS=x86_64-linux-android scripts/build-native.sh android
# Prebuild writes into package.json.
kept=$(mktemp)
cp package.json "$kept"
pnpm exec expo prebuild --platform android --clean --no-install
cp "$kept" package.json
rm "$kept"
cd android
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
