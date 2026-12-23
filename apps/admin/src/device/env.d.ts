// The build settings the admin app reads. Expo inlines them when it bundles.
declare namespace NodeJS {
  interface ProcessEnv {
    /** The hub's absolute base URL. Its origin is the only one the page may connect to. */
    readonly EXPO_PUBLIC_HUB_URL?: string;
    /** The hub's encoded ML-DSA-87 root key, in base64url. */
    readonly EXPO_PUBLIC_HUB_ROOT_KEY?: string;
    /** The operations service's origin, optional. The page may connect to it as well. */
    readonly EXPO_PUBLIC_OPS_URL?: string;
    /** Where the source of this build is, for "Free software". By default the repository of Whitespace. */
    readonly EXPO_PUBLIC_SOURCE_URL?: string;
    /** The commit or release of this build, for "Free software". Without it the page names none. */
    readonly EXPO_PUBLIC_VERSION?: string;
  }
}
