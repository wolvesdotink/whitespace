/**
 * Whether the composer offers videos and sound. Off until moderators can see
 * a reported video in the admin app. A build turns it on with
 * `EXPO_PUBLIC_RECORDINGS=on`, as the browser suite does.
 */
export const RECORDINGS_OFFERED = process.env.EXPO_PUBLIC_RECORDINGS === "on";

/**
 * Whether the story writer offers a video too, in a build that offers videos
 * and sound. Off until the hub takes video stories, which waits for the apps
 * people use to show them. A build turns it on with
 * `EXPO_PUBLIC_VIDEO_STORIES=on`.
 */
export const VIDEO_STORIES_OFFERED = process.env.EXPO_PUBLIC_VIDEO_STORIES === "on";
