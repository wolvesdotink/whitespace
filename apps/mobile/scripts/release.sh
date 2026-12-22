#!/usr/bin/env bash
# Builds the phone app for the stores, for one hub. It uploads nothing.
#
#   release.sh android <out-dir>       an app bundle, and an .apk to install
#   release.sh ios <out-dir>           an archive, and an .ipa to upload
#   release.sh ios-unsigned <out-dir>  the archive alone, without an account
#
# The settings come from the environment, or from the file outside the
# repository that WS_RELEASE_SETTINGS names. docs/app-stores.md explains each.
# Needs the toolchain of rust-toolchain.toml, `pnpm install`, and Xcode with
# CocoaPods or the Android SDK. It makes apps/mobile/ios or android anew.
set -euo pipefail
what=${1:-} out=${2:-}
needs="WS_HUB_URL WS_HUB_ROOT_KEY WS_WEB_APP_URL WS_APP_VERSION WS_APP_BUILD"
case $what in
  android) needs="$needs WS_FIREBASE_CONFIG WS_ANDROID_KEYSTORE WS_ANDROID_KEYSTORE_PASSWORD WS_ANDROID_KEY_ALIAS ANDROID_HOME ANDROID_NDK_HOME" ;;
  ios) needs="$needs WS_APPLE_TEAM_ID WS_APPLE_API_KEY WS_APPLE_API_KEY_ID WS_APPLE_API_ISSUER" ;;
  ios-unsigned) ;;
  *) out= ;;
esac
stop() {
  echo "release.sh: $1" >&2
  exit 2
}
[ -n "$out" ] || stop "usage: release.sh android|ios|ios-unsigned <out-dir>"
[ -d "$out" ] || stop "$out is no folder"
out=$(cd "$out" && pwd -P)
root=$(cd "$(dirname "$0")/../../.." && pwd -P)

if [ -n "${WS_RELEASE_SETTINGS:-}" ]; then
  [ -f "$WS_RELEASE_SETTINGS" ] || stop "WS_RELEASE_SETTINGS names no file"
  settings=$(cd "$(dirname "$WS_RELEASE_SETTINGS")" && pwd -P)/$(basename "$WS_RELEASE_SETTINGS")
  case $settings in "$root"/*) stop "keep the settings outside the repository: it is public" ;; esac
  set -a
  # shellcheck source=/dev/null
  . "$settings"
  set +a
fi

missing=
for name in $needs; do
  [ -n "${!name:-}" ] || missing="$missing $name"
done
case $missing in *WS_ANDROID_KEYSTORE*)
  cat >&2 <<'HELP'
Make the upload key once, keep the file and its password outside the
repository, and keep a copy of both. keytool asks for the password:
  keytool -genkeypair -storetype PKCS12 -keystore whitespace-upload.p12 \
    -alias upload -keyalg RSA -keysize 4096 -validity 10000 -dname CN=Whitespace
HELP
  ;;
esac
[ -z "$missing" ] || stop "not set:$missing"
for name in WS_HUB_URL WS_WEB_APP_URL; do
  [[ ${!name} =~ ^https://[a-z0-9.-]+(:[0-9]+)?$ ]] || stop "$name has to be https:// and a host"
done
[[ $WS_APP_VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || stop "WS_APP_VERSION has to look like 1.0.0"
[[ $WS_APP_BUILD =~ ^[1-9][0-9]*$ ]] || stop "WS_APP_BUILD has to be a whole number from 1"
for name in WS_HUB_ROOT_KEY WS_ANDROID_KEYSTORE WS_APPLE_API_KEY; do
  case " $needs " in *" $name "*) [[ ${!name} == /* && -f ${!name} ]] || stop "$name has to be the full path of a file" ;; esac
done
# The secret half has 65 bytes, and would be in every app.
[ "$(wc -c <"$WS_HUB_ROOT_KEY")" -eq 2593 ] || stop "WS_HUB_ROOT_KEY is not a root.public of ws-rootkey"

EXPO_PUBLIC_HUB_ROOT_KEY=$(base64 <"$WS_HUB_ROOT_KEY" | tr '+/' '-_' | tr -d '=\n')
export EXPO_PUBLIC_HUB_ROOT_KEY EXPO_PUBLIC_HUB_URL=$WS_HUB_URL EXPO_NO_TELEMETRY=1 CI=1 LANG=en_US.UTF-8
export WS_WEB_APP_URL WS_APP_VERSION WS_APP_BUILD

cd "$root"
name=whitespace-$WS_APP_VERSION-$WS_APP_BUILD-$(git rev-parse --short=12 HEAD)
[ -z "$(git status --porcelain)" ] || name=$name-modified
# Metro keeps its cache there, and does not know that an EXPO_PUBLIC_ value changed.
TMPDIR=$(mktemp -d)
export TMPDIR
# Prebuild rewrites two scripts of package.json.
cp apps/mobile/package.json "$TMPDIR/package.json"
trap 'cp "$TMPDIR/package.json" "$root/apps/mobile/package.json"; rm -rf "$TMPDIR"' EXIT

holds_hub() {
  for value in "$EXPO_PUBLIC_HUB_ROOT_KEY" "$WS_HUB_URL"; do
    LC_ALL=C grep -qF "$value" "$1" || stop "the app does not hold the hub's address and root key"
  done
}

if [ "$what" = android ]; then
  apps/mobile/scripts/build-native.sh android
  cd apps/mobile
  pnpm exec expo prebuild --platform android --clean --no-install
  # Prebuild signs a release with a key everybody has. Lint misses the push
  # texts in the default language, which modules/push holds, not the app.
  cat >>android/app/build.gradle <<'GRADLE'
android {
  signingConfigs {
    upload {
      storeFile file(System.getenv("WS_ANDROID_KEYSTORE"))
      storePassword System.getenv("WS_ANDROID_KEYSTORE_PASSWORD")
      keyAlias System.getenv("WS_ANDROID_KEY_ALIAS")
      keyPassword System.getenv("WS_ANDROID_KEYSTORE_PASSWORD")
    }
  }
  buildTypes { release { signingConfig signingConfigs.upload } }
  lint { disable "ExtraTranslation" }
}
GRADLE
  # The client core is built for arm64 alone (scripts/build-native.sh).
  (cd android && ./gradlew bundleRelease assembleRelease --no-daemon -PreactNativeArchitectures=arm64-v8a)
  built=android/app/build/outputs
  unzip -p $built/bundle/release/app-release.aab base/assets/index.android.bundle >"$TMPDIR/bundle"
  holds_hub "$TMPDIR/bundle"
  cp $built/bundle/release/app-release.aab "$out/$name.aab"
  cp $built/apk/release/app-release.apk "$out/$name.apk"
  # What the web server names in assetlinks.json, until Google signs the app.
  keytool -list -v -keystore "$WS_ANDROID_KEYSTORE" -alias "$WS_ANDROID_KEY_ALIAS" \
    -storepass:env WS_ANDROID_KEYSTORE_PASSWORD | grep 'SHA256:'
  ls "$out/$name.aab" "$out/$name.apk"
  exit
fi

IOS_TARGETS=${IOS_TARGETS:-aarch64-apple-ios} apps/mobile/scripts/build-native.sh ios
cd apps/mobile
pnpm exec expo prebuild --platform ios --clean --no-install
(cd ios && pod install)
if [ "$what" = ios ]; then
  # Xcode makes the certificate and the profile at Apple with this key.
  sign=(-allowProvisioningUpdates -authenticationKeyPath "$WS_APPLE_API_KEY"
    -authenticationKeyID "$WS_APPLE_API_KEY_ID" -authenticationKeyIssuerID "$WS_APPLE_API_ISSUER")
  team=("DEVELOPMENT_TEAM=$WS_APPLE_TEAM_ID" CODE_SIGN_STYLE=Automatic)
else
  sign=(-quiet) team=(CODE_SIGNING_ALLOWED=NO)
fi
xcodebuild archive -workspace ios/Whitespace.xcworkspace -scheme Whitespace -configuration Release \
  -destination generic/platform=iOS -derivedDataPath "$TMPDIR/build" -archivePath "$out/$name.xcarchive" \
  "${sign[@]}" "${team[@]}"
holds_hub "$out/$name.xcarchive/Products/Applications/Whitespace.app/main.jsbundle"
if [ "$what" = ios ]; then
  options=$TMPDIR/export.plist
  plutil -create xml1 "$options"
  plutil -insert method -string app-store-connect "$options"
  plutil -insert destination -string export "$options"
  plutil -insert teamID -string "$WS_APPLE_TEAM_ID" "$options"
  plutil -insert manageAppVersionAndBuildNumber -bool NO "$options"
  xcodebuild -exportArchive -archivePath "$out/$name.xcarchive" -exportOptionsPlist "$options" \
    -exportPath "$TMPDIR/export" "${sign[@]}"
  cp "$TMPDIR"/export/*.ipa "$out/$name.ipa"
fi
ls -d "$out/$name".*
