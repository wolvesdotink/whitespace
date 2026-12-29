// app.json, and what the generated projects need beyond it: texts that the
// phone shows, not the app, and what a release (scripts/release.sh) sets.
// Without those settings the app has no version of its own and opens no web
// address.

const { mkdir, writeFile } = require("node:fs/promises");
const { join } = require("node:path");
const {
  AndroidConfig,
  withAndroidManifest,
  withDangerousMod,
  withInfoPlist,
} = require("expo/config-plugins");

const catalogue = (language) => require(`../../packages/i18n/messages/phone/${language}.json`);

/** The sentences of a push, which the phone shows while the app is closed. The hub names two. */
const words = (language) => {
  const text = catalogue(language);
  return {
    push_title: text["push.title"],
    push_body: text["push.body"],
    push_news_title: text["push.newsTitle"],
    push_news_body: text["push.newsBody"],
    push_channel: text["push.heading"],
  };
};

/** As `RECORDINGS_OFFERED` of src/recordings/offered.ts. */
const films = () => process.env.EXPO_PUBLIC_RECORDINGS === "on";

/**
 * What an iPhone says as it asks for the camera, and for the microphone in a
 * build that records videos. For the photos the app never
 * asks, but Apple refuses an upload without the text, since the picker's code
 * could.
 */
const permissions = (language) => ({
  NSPhotoLibraryUsageDescription: catalogue(language)["permission.photos"],
  // For the question before an act with the key to the account (modules/vault).
  NSFaceIDUsageDescription: catalogue(language)["lock.reason"],
  NSCameraUsageDescription:
    catalogue(language)[films() ? "permission.cameraAndFilm" : "permission.camera"],
  ...(films() && { NSMicrophoneUsageDescription: catalogue(language)["permission.microphone"] }),
});

/**
 * The image picker's own plugin gives an iPhone this text only together with
 * Android's permission to record, and Android's camera app records the sound
 * itself. So that plugin takes the text away, and this one puts it back: what
 * comes first in the list of plugins has the last word.
 */
const withMicrophoneText = (config) =>
  withInfoPlist(config, (mod) => {
    if (films()) {
      mod.modResults.NSMicrophoneUsageDescription = catalogue("en")["permission.microphone"];
    }
    return mod;
  });

const locale = (language) => ({
  ios: { ...permissions(language), "Localizable.strings": words(language) },
  android: words(language),
});

// The web app's pages that people send each other. deploy/setup.sh names
// the same paths in the file that the web server serves, and
// src/app/+native-intent.tsx looks at the whole address.
const LINKS = [
  "/u/",
  "/post-comments/",
  "/organisation-page/",
  "/project-page/",
  "/account-stories/",
];

/**
 * Google Play takes the camera's permission to mean that the app needs a
 * camera, and hides it from a device without one unless this says otherwise.
 */
const withoutCameraToo = (config) =>
  withAndroidManifest(config, (mod) => {
    mod.modResults.manifest["uses-feature"] = ["camera", "camera.autofocus"].map((name) => ({
      $: { "android:name": `android.hardware.${name}`, "android:required": "false" },
    }));
    return mod;
  });

/**
 * Changes of the system during which Android leaves the app's screen as it is.
 * For any change that the manifest does not name, it makes the screen anew,
 * which then starts at the first page and has lost what somebody typed. Bold
 * text (`fontWeightAdjustment`) is left to it, as React Native draws that only
 * on a new screen.
 */
const STAYS_OPEN = ["fontScale", "density"];

const screenStaysOpen = (config) =>
  withAndroidManifest(config, (mod) => {
    const activity = AndroidConfig.Manifest.getMainActivityOrThrow(mod.modResults);
    const named = activity.$["android:configChanges"]?.split("|") ?? [];
    activity.$["android:configChanges"] = [...new Set([...named, ...STAYS_OPEN])].join("|");
    return mod;
  });

/**
 * Android's player reads a video from the app's own server on 127.0.0.1
 * (packages/crypto/README.md), and the flows on an emulator (e2e/phone) reach
 * their hub there. Both speak plain HTTP. Every other address stays closed to
 * plain HTTP. A development build also reads from Metro.
 */
const plainOnThisPhone = (config) =>
  withDangerousMod(
    withAndroidManifest(config, (mod) => {
      const app = AndroidConfig.Manifest.getMainApplicationOrThrow(mod.modResults);
      app.$["android:networkSecurityConfig"] = "@xml/network_security_config";
      return mod;
    }),
    [
      "android",
      async (mod) => {
        const write = async (build, inside) => {
          const folder = join(mod.modRequest.platformProjectRoot, `app/src/${build}/res/xml`);
          await mkdir(folder, { recursive: true });
          const text = `<network-security-config>\n  ${inside}\n</network-security-config>\n`;
          await writeFile(join(folder, "network_security_config.xml"), text);
        };
        const clear = 'cleartextTrafficPermitted="true"';
        const here = '<domain includeSubdomains="false">127.0.0.1</domain>';
        await write("main", `<domain-config ${clear}>${here}</domain-config>`);
        for (const build of ["debug", "debugOptimized"]) {
          await write(build, `<base-config ${clear} />`);
        }
        return mod;
      },
    ],
  );

module.exports = ({ config }) => {
  const { WS_WEB_APP_URL, WS_APP_VERSION, WS_APP_BUILD, WS_PICTURES } = process.env;
  const { NODE_ENV, EXPO_PUBLIC_WEB_APP_URL } = process.env;
  // Passkeys belong for good to the host that the build names. `expo export`
  // and Gradle set NODE_ENV, and the development server does not.
  if (NODE_ENV === "production" && !EXPO_PUBLIC_WEB_APP_URL)
    throw new Error("Set EXPO_PUBLIC_WEB_APP_URL to the web app's address, or to http://localhost");
  const host = WS_WEB_APP_URL && new URL(WS_WEB_APP_URL).host;
  return {
    ...config,
    version: WS_APP_VERSION || config.version,
    // Only the development build is opened by it. Any app can use a scheme.
    scheme: WS_APP_VERSION ? undefined : config.scheme,
    ios: {
      ...config.ios,
      ...(WS_APP_BUILD && { buildNumber: WS_APP_BUILD }),
      infoPlist: {
        ...config.ios?.infoPlist,
        NSFaceIDUsageDescription: permissions("en").NSFaceIDUsageDescription,
      },
      // `development` or `production`, by the build (modules/push/ios).
      entitlements: { "aps-environment": "$(APS_ENVIRONMENT)" },
      ...(host && { associatedDomains: [`applinks:${host}`, `webcredentials:${host}`] }),
    },
    android: {
      ...config.android,
      ...(WS_APP_BUILD && { versionCode: Number(WS_APP_BUILD) }),
      ...(host && {
        intentFilters: [
          {
            action: "VIEW",
            autoVerify: true,
            category: ["BROWSABLE", "DEFAULT"],
            data: LINKS.map((pathPrefix) => ({ scheme: "https", host, pathPrefix })),
          },
        ],
      }),
    },
    // The screens of the picture comparison take the place of the app's own.
    ...(WS_PICTURES && { extra: { router: { root: "e2e/pictures/app" } } }),
    plugins: [
      ...(config.plugins ?? []),
      withMicrophoneText,
      [
        "expo-image-picker",
        {
          photosPermission: permissions("en").NSPhotoLibraryUsageDescription,
          cameraPermission: permissions("en").NSCameraUsageDescription,
          microphonePermission: false,
        },
      ],
      withoutCameraToo,
      screenStaysOpen,
      plainOnThisPhone,
    ],
    locales: { en: locale("en"), de: locale("de") },
  };
};
