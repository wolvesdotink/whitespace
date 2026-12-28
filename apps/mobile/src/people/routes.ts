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

/** Who likes one of the account's own live stories, or the numbers of one in the voice of `organisation`. */
export function storyLikersHref(storyId: string, organisation?: string): Href {
  return {
    pathname: "/story-likes/[story]",
    params: { story: storyId, ...(organisation !== undefined && { organisation }) },
  };
}

/** Where one of the account's own posts shows, or with `organisation` one in its voice. */
export function postPagesHref(postId: string, organisation?: string): Href {
  return {
    pathname: "/post-pages/[post]",
    params: { post: postId, ...(organisation !== undefined && { organisation }) },
  };
}

/**
 * The published comments under a post. `author`, when the app knows it,
 * lets the screen offer the post's author what only the author can do.
 * `comment` names one of them, for a report. `organisation` is the one that
 * wrote the post, where the account decides about its comments.
 */
export function commentsHref(
  postId: string,
  author?: string,
  comment?: string,
  organisation?: string,
): Href {
  return {
    pathname: "/post-comments/[post]",
    params: {
      post: postId,
      ...(author !== undefined && { author }),
      ...(comment !== undefined && { comment }),
      ...(organisation !== undefined && { organisation }),
    },
  };
}

/** The comments hidden under one of the account's posts, or under one by `organisation`. */
export function hiddenCommentsHref(postId: string, organisation?: string): Href {
  return {
    pathname: "/hidden-comments/[post]",
    params: { post: postId, ...(organisation !== undefined && { organisation }) },
  };
}

/** The form that reports another account's post, or with `commentId` a comment under it. */
export function reportHref(postId: string, commentId?: string): Href {
  return {
    pathname: "/report/[post]",
    params: { post: postId, ...(commentId !== undefined && { comment: commentId }) },
  };
}

/** The form that reports another account's story, or with `mention` that it mentions the reader. */
export function reportStoryHref(storyId: string, mention = false): Href {
  return {
    pathname: "/report/story/[story]",
    params: { story: storyId, ...(mention && { about: "mention" }) },
  };
}

/** The form that reports another account's profile, by the account's id. */
export function reportProfileHref(account: string): Href {
  return { pathname: "/report/profile/[account]", params: { account } };
}

/** The live stories of an account, or in a project, beginning with the one that somebody shares. */
export function sharedStoryHref(account: string, story: string, inProject = false): Href {
  return {
    pathname: "/account-stories/[account]",
    params: { account, story, ...(inProject && { of: "project" }) },
  };
}

/** The live stories in a project, by its id, for the account or for `organisation`. */
export function projectStoriesHref(project: string, organisation: string | null = null): Href {
  return {
    pathname: "/account-stories/[account]",
    params: {
      account: project,
      of: "project",
      ...(organisation !== null && { organisation }),
    },
  };
}

/** The live stories of an account, by id. `role` is the account's own in that organisation. */
export function storiesHref(account: string, role: Role | null = null): Href {
  return {
    pathname: "/account-stories/[account]",
    params: { account, ...(role !== null && { role }) },
  };
}
