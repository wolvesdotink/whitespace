// The build settings the app reads. Expo inlines them when it bundles.
declare namespace NodeJS {
  interface ProcessEnv {
    /** The hub's base URL, or a path such as `/` for the page's own origin on the web. */
    readonly EXPO_PUBLIC_HUB_URL?: string;
    /** The hub's encoded ML-DSA-87 root key, in base64url. */
    readonly EXPO_PUBLIC_HUB_ROOT_KEY?: string;
    /** Where the source of this build is, for "Free software". By default the repository of Whitespace. */
    readonly EXPO_PUBLIC_SOURCE_URL?: string;
    /** The commit or release of this build, for "Free software". Without it the page names none. */
    readonly EXPO_PUBLIC_VERSION?: string;
    /** `open` shows the way to connect a computer of one's own (`node/open.ts`). */
    readonly EXPO_PUBLIC_OWN_COMPUTER?: string;
    /** `on` offers messages between two people (`src/messages/offered.ts`). */
    readonly EXPO_PUBLIC_MESSAGES?: string;
    /** `on` offers requests to work together and their terms (`src/collaborations/offered.ts`). */
    readonly EXPO_PUBLIC_COLLABORATIONS?: string;
    /** `on` offers the way back into an account by mail (`src/email/offered.ts`). */
    readonly EXPO_PUBLIC_WAY_BACK?: string;
    /** `on` lets the composer publish videos and sound (`src/recordings/offered.ts`). */
    readonly EXPO_PUBLIC_RECORDINGS?: string;
    /** `on` lets the story writer publish videos, beside `EXPO_PUBLIC_RECORDINGS=on` (`src/recordings/offered.ts`). */
    readonly EXPO_PUBLIC_VIDEO_STORIES?: string;
    /** `on` offers an owner to make a project public (`src/members/offered.ts`). */
    readonly EXPO_PUBLIC_PROJECTS?: string;
    /** `on` offers following an organisation and posting as one (`src/members/offered.ts`). */
    readonly EXPO_PUBLIC_VOICES?: string;
    /**
     * The web app's address. Its host is the one that passkeys belong to, for good, and a phone
     * app opens and shares its links. Only the development server runs without it.
     */
    readonly EXPO_PUBLIC_WEB_APP_URL?: string;
  }
}
