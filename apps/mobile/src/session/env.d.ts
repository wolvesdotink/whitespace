// The build settings the app reads. Expo inlines them when it bundles.
declare namespace NodeJS {
  interface ProcessEnv {
    /** The hub's base URL, or a path such as `/` for the page's own origin on the web. */
    readonly EXPO_PUBLIC_HUB_URL?: string;
    /** The hub's encoded ML-DSA-87 root key, in base64url. */
    readonly EXPO_PUBLIC_HUB_ROOT_KEY?: string;
    /** The web app's address, whose links a phone app opens and shares. Without it, it does neither. */
    readonly EXPO_PUBLIC_WEB_APP_URL?: string;
  }
}
