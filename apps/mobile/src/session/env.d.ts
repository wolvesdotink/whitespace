// The build settings the app reads. Expo inlines them when it bundles.
declare namespace NodeJS {
  interface ProcessEnv {
    /** The hub's base URL, or a path such as `/` for the page's own origin on the web. */
    readonly EXPO_PUBLIC_HUB_URL?: string;
    /** The hub's encoded ML-DSA-87 root key, in base64url. */
    readonly EXPO_PUBLIC_HUB_ROOT_KEY?: string;
    /** The origin of the web app, for the addresses an installed app shares. Without it, it shares none. */
    readonly EXPO_PUBLIC_WEB_URL?: string;
  }
}
