// The build settings the admin app reads. Expo inlines them when it bundles.
declare namespace NodeJS {
  interface ProcessEnv {
    /** The hub's absolute base URL. Its origin is the only one the page may connect to. */
    readonly EXPO_PUBLIC_HUB_URL?: string;
    /** The hub's encoded ML-DSA-87 root key, in base64url. */
    readonly EXPO_PUBLIC_HUB_ROOT_KEY?: string;
    /** The operations service's origin, optional. The page may connect to it as well. */
    readonly EXPO_PUBLIC_OPS_URL?: string;
  }
}
