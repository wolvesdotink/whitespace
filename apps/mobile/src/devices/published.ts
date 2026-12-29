// What a device of the account published, for the page of a blocked one.

import type { ApiClient, components } from "@whitespace/api-client";
import type { ViewerState, WhitespaceCrypto } from "@whitespace/crypto";
import type { Href } from "expo-router";
import { commentsHref, postPagesHref, projectStoriesHref, storiesHref } from "../people/routes";
import { readByOf } from "../places/pages";
import type { AccountApi, Outcome, Post, PostPart } from "../session/controller";
import type { CryptoCore } from "../session/environment-types";
import { problemOf } from "../session/problems";
import type { Page } from "../state/pagedList";

export const PUBLISHED_KINDS = ["posts", "comments", "stories"] as const;
export type PublishedKind = (typeof PUBLISHED_KINDS)[number];

/** Something the device signed. The person can delete it even where the app cannot show it. */
export type DeviceEntry = {
  readonly id: string;
  /** Its words, or the description of what it shows. Null where this app cannot show it. */
  readonly text: string | null;
  /** In seconds since the Unix epoch. Null for a story that this app cannot show. */
  readonly at: number | null;
  /** Where it stands, or null where the app knows no such page. */
  readonly href: Href | null;
  /** The state of a comment that is not published, by the hub's word. */
  readonly state?: string;
};

/**
 * Whether the hub listed some that did not verify as signed by the device. They
 * are not in the list: the person would delete what they cannot see, on the
 * hub's word that the device published it.
 */
export type DeviceEntryMeta = { readonly failed: boolean };

export type DeviceEntries = Page<DeviceEntry, DeviceEntryMeta>;

/** The page of what the device with this key id published. */
export function deviceContentHref(device: string): Href {
  return { pathname: "/device-content/[device]", params: { device } };
}

const wordsOf = (parts: readonly PostPart[]) =>
  parts
    .flatMap((part) => {
      if (part.kind === "text") return part.text;
      if (part.kind === "image") return part.image.altText;
      return part.kind === "recording" ? [part.recording.title, part.recording.altText] : [];
    })
    .filter((words) => words !== "")
    .join(" ");

const ofPost = (post: Extract<Post, { kind: "text" }>): DeviceEntry => {
  const { id, parts, publishedAt: at } = post;
  const shown = parts.some(({ kind }) => kind !== "unsupported");
  // The page of a post that nobody else reads is the one of its places.
  const href = readByOf(post) === "author" ? postPagesHref(id) : commentsHref(id, post.author);
  return { id, text: shown ? wordsOf(parts) : null, at, href };
};

/** Reads what a device published, for the session of `account`. */
export function readPublished({
  hub,
  core,
  crypto,
  account,
  viewer: pins,
  verifyOwn,
}: {
  hub: ApiClient;
  core: Pick<CryptoCore, "namesSigner" | "readOwnComments" | "readDeviceStories">;
  crypto: WhitespaceCrypto;
  account: string;
  /** What verifies the account's own content, or null once the session is over. */
  viewer: () => Promise<ViewerState | null>;
  verifyOwn: (page: components["schemas"]["PostPage"]) => Promise<Outcome<Post[]>>;
}): AccountApi["readPublished"] {
  return async (device, kind, cursor) => {
    const from = cursor === null ? {} : { cursor };
    // The list keeps the `meta` of the page before where a page has none, so
    // what one page says holds until the first is read again.
    const failing = (failed: boolean) =>
      cursor === null || failed ? { meta: { failed } } : undefined;
    if (kind === "posts") {
      const answer = await hub.get("/posts/own", { query: { device, ...from } });
      if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "signed") };
      const { posts: listed, next_cursor: nextCursor = null } = answer.data;
      const signed = listed.filter(({ post }) => core.namesSigner(post, device));
      const posts = await verifyOwn({ ...answer.data, posts: signed });
      if (!posts.ok) return posts;
      const items = posts.value.flatMap((post) => (post.kind === "text" ? ofPost(post) : []));
      const meta = failing(items.length < listed.length);
      return { ok: true, value: { items, nextCursor, ...meta } };
    }
    const viewer = await pins();
    if (viewer === null) return { ok: false, problem: { kind: "unexpected" } };
    if (kind === "comments") {
      const page = await core.readOwnComments({ client: hub, viewer, account, device, ...from });
      if (!page.ok) return { ok: false, problem: problemOf(page.error, "signed") };
      const items = page.comments.map(({ comment, state, receivedAt }): DeviceEntry => {
        const { commentIdText: id, postIdText, text } = comment;
        const href = commentsHref(postIdText, undefined, id);
        const known = { id, text, at: receivedAt, href };
        return state === "published" ? known : { ...known, state };
      });
      const { nextCursor } = page;
      return { ok: true, value: { items, nextCursor, ...failing(page.failed > 0) } };
    }
    const list = await core.readDeviceStories({ crypto, client: hub, viewer, account, device });
    if (!list.ok) return { ok: false, problem: problemOf(list.error, "signed") };
    const items = list.stories.map(({ story, project }): DeviceEntry => {
      const { content, words } = story;
      const texts = content.kind === "text" ? [content.text] : [words?.text, content.altText];
      return {
        id: story.storyIdText,
        text: texts.filter(Boolean).join(" "),
        at: story.publishedAt,
        href: project === null ? storiesHref(account) : projectStoriesHref(project),
      };
    });
    const unsupported = list.unsupported.map((id) => ({ id, text: null, at: null, href: null }));
    const value = { items: [...items, ...unsupported], nextCursor: null };
    return { ok: true, value: { ...value, ...failing(list.failed > 0) } };
  };
}
