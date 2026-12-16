// Turns a paged list's snapshot and its posts into what `Timeline` shows.
// Every page that lists posts or accounts goes through here, so their
// states read the same.

import type { MessageId } from "@whitespace/i18n";
import type { IntlShape } from "react-intl";
import type { Post } from "../session/controller";
import { messageOf } from "../session/problems";
import type { ListSnapshot, PagedList } from "../state/pagedList";
import type { TimelineItem, TimelineMore, TimelineStatus } from "./Timeline";

type Labels = { loading: MessageId; loadingMore: MessageId; loadMore: MessageId };

const POST_LABELS: Labels = {
  loading: "timeline.loading",
  loadingMore: "timeline.loadingMore",
  loadMore: "timeline.loadMore",
};

export function listStatus<T extends { readonly id: string }>(
  snapshot: ListSnapshot<T>,
  list: PagedList<T>,
  intl: IntlShape,
  labels: Labels = POST_LABELS,
): TimelineStatus {
  const { first } = snapshot;
  switch (first.kind) {
    case "idle":
    case "loading":
      return { kind: "loading", label: intl.formatMessage({ id: labels.loading }) };
    case "error": {
      const { id, values } = messageOf(first.problem);
      return {
        kind: "error",
        message: intl.formatMessage({ id }, values),
        retry: {
          label: intl.formatMessage({ id: "common.tryAgain" }),
          // With posts on screen, trying again is a refresh that keeps them.
          onPress: () => void (snapshot.items.length > 0 ? list.refresh() : list.retry()),
        },
      };
    }
    case "ready":
      return { kind: "ready" };
  }
}

export function listMore<T extends { readonly id: string }>(
  snapshot: ListSnapshot<T>,
  list: PagedList<T>,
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
      const { id, values } = messageOf(more.problem);
      return {
        kind: "error",
        message: intl.formatMessage({ id }, values),
        retry: {
          label: intl.formatMessage({ id: "common.tryAgain" }),
          onPress: () => void list.loadMore(),
          disabled: snapshot.refreshing,
        },
      };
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

/** A post as a timeline entry, with its date in the person's language. */
export function postItem(
  post: Post,
  intl: IntlShape,
  extra: Pick<Extract<TimelineItem, { kind: "text" }>, "byline" | "menu"> = {},
): TimelineItem {
  switch (post.kind) {
    case "text":
      return {
        id: post.id,
        kind: "text",
        // An image shows as a sentence with its alt text until the app
        // draws images.
        text: post.parts
          .map((part) => {
            if (part.kind === "text") return part.text;
            if (part.altText === "") return intl.formatMessage({ id: "timeline.imageWithoutAlt" });
            return intl.formatMessage({ id: "timeline.image" }, { alt: part.altText });
          })
          .join("\n\n"),
        date: intl.formatDate(new Date(post.publishedAt * 1000), { dateStyle: "medium" }),
        ...extra,
      };
    case "unverified":
      return {
        id: post.id,
        kind: "notice",
        text: intl.formatMessage({ id: "timeline.unverified" }),
      };
    case "unsupported":
      return {
        id: post.id,
        kind: "notice",
        text: intl.formatMessage({ id: "timeline.unsupported" }),
      };
  }
}
