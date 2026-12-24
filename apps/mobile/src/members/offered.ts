/**
 * Whether an owner is offered to make a project public, and the search looks
 * for projects. Off until step 16 of
 * docs/decisions/0007-organisation-voice.md: until then the hub refuses it to
 * everybody. A build turns it on with `EXPO_PUBLIC_PROJECTS=on`.
 */
export const PROJECTS_OFFERED = process.env.EXPO_PUBLIC_PROJECTS === "on";

/**
 * Whether organisations can be followed and can post. Off until step 18 of
 * the same decision, as at the hub. A build turns it on with `EXPO_PUBLIC_VOICES=on`.
 */
export const VOICES_OFFERED = process.env.EXPO_PUBLIC_VOICES === "on";

/** Whether posts can show on a page beside their author's. */
export const PLACES_OFFERED = PROJECTS_OFFERED || VOICES_OFFERED;
