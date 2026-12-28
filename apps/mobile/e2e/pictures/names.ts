// What the spec and the page it opens both name. The spec runs in Node, which
// cannot load the screens themselves.

/** The time in the pictures, in seconds since the Unix epoch. */
export const NOW = 1_800_000_000;

export const BOARD_NAMES = [
  "feed",
  "person",
  "comments",
  "compose",
  "photos",
  "stories",
  "parts",
] as const;
export type BoardName = (typeof BOARD_NAMES)[number];
