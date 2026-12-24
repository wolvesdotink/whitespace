import type { Href } from "expo-router";
import type { Role } from "../organisations/api";
import type { Published } from "../session/controller";

/**
 * The page of the account with `handle`. `account`, when the app knows it,
 * lets the page tell a handle that changed or an account that was deleted
 * from a handle nobody has.
 */
export function pageHref(handle: string, account?: string): Href {
  return {
    pathname: "/u/[handle]",
    params: { handle, ...(account !== undefined && { account }) },
  };
}

/** Who likes one of the account's own posts, or how many like one by `organisation`. */
export function likersHref(postId: string, organisation?: string): Href {
  return {
    pathname: "/likes/[post]",
    params: { post: postId, ...(organisation !== undefined && { organisation }) },
  };
}

/** Who published a post or a story in the voice of `organisation`. */
export function publishedByHref(what: Published, content: string, organisation: string): Href {
  return { pathname: "/published-by/[content]", params: { content, organisation, what } };
}

/** Where one of the account's own posts shows. */
export function postPagesHref(postId: string): Href {
  return { pathname: "/post-pages/[post]", params: { post: postId } };
}

/**
 * The published comments under a post. `author`, when the app knows it,
 * lets the screen offer the post's author what only the author can do.
 * `comment` names one of them, for a report.
 */
export function commentsHref(postId: string, author?: string, comment?: string): Href {
  return {
    pathname: "/post-comments/[post]",
    params: {
      post: postId,
      ...(author !== undefined && { author }),
      ...(comment !== undefined && { comment }),
    },
  };
}

/** The comments the account hid under one of its posts. */
export function hiddenCommentsHref(postId: string): Href {
  return { pathname: "/hidden-comments/[post]", params: { post: postId } };
}

/** The form that reports another account's post, or with `commentId` a comment under it. */
export function reportHref(postId: string, commentId?: string): Href {
  return {
    pathname: "/report/[post]",
    params: { post: postId, ...(commentId !== undefined && { comment: commentId }) },
  };
}

/** The form that reports another account's story. */
export function reportStoryHref(storyId: string): Href {
  return { pathname: "/report/story/[story]", params: { story: storyId } };
}

/** The form that reports another account's profile, by the account's id. */
export function reportProfileHref(account: string): Href {
  return { pathname: "/report/profile/[account]", params: { account } };
}

/** The live stories of an account, by id. `role` is the account's own in that organisation. */
export function storiesHref(account: string, role: Role | null = null): Href {
  return {
    pathname: "/account-stories/[account]",
    params: { account, ...(role !== null && { role }) },
  };
}
