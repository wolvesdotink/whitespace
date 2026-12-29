// Turns a paged list's snapshot and its posts into what `Timeline` shows.
// Every page that lists posts or accounts goes through here, so their
// states read the same.

import type { MessageId } from "@whitespace/i18n";
import type { IntlShape } from "react-intl";
import { wayOut } from "../components/wayOut";
import type { Post, PostPart } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import type { ListSnapshot, PagedList } from "../state/pagedList";
import { advertisingOf } from "./advertising";
import { cameBackLine } from "./cameBack";
import type { TimelineBlock, TimelineItem, TimelineMore, TimelineStatus } from "./Timeline";

type Labels = { loading: MessageId; loadingMore: MessageId; loadMore: MessageId };

const POST_LABELS: Labels = {
  loading: "timeline.loading",
  loadingMore: "timeline.loadingMore",
  loadMore: "timeline.loadMore",
};

export function listStatus<T extends { readonly id: string }, M = undefined>(
  snapshot: ListSnapshot<T, M>,
  list: PagedList<T, M>,
  intl: IntlShape,
  labels: Labels = POST_LABELS,
): TimelineStatus {
  const { first } = snapshot;
  switch (first.kind) {
    case "idle":
    case "loading":
      return { kind: "loading", label: intl.formatMessage({ id: labels.loading }) };
    case "error": {
      // With posts on screen, trying again is a refresh that keeps them.
      const again = () => void (snapshot.items.length > 0 ? list.refresh() : list.retry());
      return failed(first.problem, intl, again);
    }
    case "ready":
      return { kind: "ready" };
  }
}

export function listMore<T extends { readonly id: string }, M = undefined>(
  snapshot: ListSnapshot<T, M>,
  list: PagedList<T, M>,
  intl: IntlShape,
  labels: Labels = POST_LABELS,
): TimelineMore {
  const { more } = snapshot;
  switch (more.kind) {
    case "end":
      return { kind: "end" };
    case "loading":
      return { kind: "loading", label: intl.formatMessage({ id: labels.loadingMore }) };
    case "error": {
      return failed(more.problem, intl, () => void list.loadMore(), snapshot.refreshing);
    }
    case "idle":
      return {
        kind: "idle",
        load: {
          label: intl.formatMessage({ id: labels.loadMore }),
          onPress: () => void list.loadMore(),
          // The refresh replaces the cursor, so the next page waits for it.
          disabled: snapshot.refreshing,
        },
      };
  }
}

/** What a failed read says, with a retry unless reading again cannot change the answer. */
function failed(problem: Problem, intl: IntlShape, onPress: () => void, disabled = false) {
  const { id, values } = messageOf(problem);
  const label = intl.formatMessage({ id: "common.tryAgain" });
  return {
    kind: "error" as const,
    message: intl.formatMessage({ id }, values),
    ...(problem.kind !== "post_gone" &&
      problem.kind !== "signed_in_only" && {
        retry: wayOut(problem, { label, onPress, disabled }, intl),
      }),
  };
}

/**
 * A post as a timeline entry, with its date in the person's language. `missing` stands for a
 * part that the app does not show.
 */
export function postItem(
  post: Post,
  intl: IntlShape,
  extra: Pick<Extract<TimelineItem, { kind: "text" }>, "byline" | "menu"> = {},
  missing = intl.formatMessage({ id: "timeline.unsupported" }),
): TimelineItem {
  switch (post.kind) {
    case "text": {
      const date = intl.formatDate(new Date(post.publishedAt * 1000), { dateStyle: "medium" });
      const blocks = blocksOf(post.parts, missing);
      const advertising = advertisingOf(post, intl);
      const header = {
        date,
        ...(advertising !== null && { advertising }),
        ...(post.paidBy !== undefined && { payer: post.paidBy.id }),
        cameBack: cameBackLine(post, intl),
        ...extra,
      };
      // A post of text alone keeps the text card, which sets short text large.
      if (blocks.every((block) => block.kind === "text")) {
        return {
          id: post.id,
          kind: "text",
          text: post.parts.map((part) => (part.kind === "text" ? part.text : "")).join("\n\n"),
          ...header,
        };
      }
      return { id: post.id, kind: "post", blocks, ...header };
    }
    case "unverified":
      return {
        id: post.id,
        kind: "notice",
        text: intl.formatMessage({ id: "timeline.unverified" }),
      };
  }
}

/** The parts of a post in order, with images that follow each other as one run. */
function blocksOf(parts: readonly PostPart[], missing: string): TimelineBlock[] {
  const blocks: TimelineBlock[] = [];
  for (const part of parts) {
    if (part.kind === "text") {
      blocks.push({ kind: "text", text: part.text });
      continue;
    }
    if (part.kind === "unsupported") {
      blocks.push({ kind: "unsupported", text: missing });
      continue;
    }
    if (part.kind === "recording") {
      blocks.push(part);
      continue;
    }
    const last = blocks.at(-1);
    if (last?.kind === "images")
      blocks[blocks.length - 1] = { kind: "images", images: [...last.images, part.image] };
    else blocks.push({ kind: "images", images: [part.image] });
  }
  return blocks;
}
