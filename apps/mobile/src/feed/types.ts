/**
 * The items of the following feed. The feed shows them in the order the
 * server sends, which is newest first (see docs/PLAN.md).
 *
 * No type here has a field for likes, followers, views or any other count.
 * Counts are for the creator only, and the feed never shows them. A test
 * fails if a field here is named like a count.
 */

/** The account that posted an item. */
export type FeedAuthor = {
  id: string;
  displayName: string;
  /** The address of the avatar image, if the account has one. */
  avatarUrl?: string;
};

/** A photo as the server describes it. */
export type FeedPhoto = {
  url: string;
  /** In pixels. The card clamps the ratio to the allowed ones. */
  width: number;
  height: number;
  /** The dominant colour as `#RRGGBB`, extracted by the server. */
  dominantColor: string;
  /** The relative luminance from 0 to 1, extracted by the server. */
  luminance?: number;
  /** The author's description of the photo, for screen readers. */
  alt?: string;
};

type FeedItemBase = {
  id: string;
  author: FeedAuthor;
  /** When the item was posted, as an ISO 8601 timestamp. */
  createdAt: string;
};

export type PhotoPost = FeedItemBase & {
  kind: "photo";
  photo: FeedPhoto;
  caption?: string;
};

export type TextPost = FeedItemBase & {
  kind: "text";
  body: string;
  /** A title makes the post an article. */
  title?: string;
};

export type FeedItem = PhotoPost | TextPost;

/** An account with a live story, for the story row. */
export type StoryPreview = {
  author: FeedAuthor;
  /** Whether this phone has opened the account's current stories. It never leaves the phone. */
  opened: boolean;
};
