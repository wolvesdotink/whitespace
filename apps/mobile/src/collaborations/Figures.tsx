import { excerptOf, PillButton, Text, useTheme } from "@whitespace/ui";
import { useEffect, useMemo, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { Choices } from "../components/Choices";
import { PagedEntries } from "../components/PagedEntries";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useLinkTo } from "../navigation/useLinkTo";
import { commentsHref } from "../people/routes";
import type { AccountApi, Post } from "../session/controller";
import { PagedList } from "../state/pagedList";
import { dateOf } from "../statements/sentences";
import type { CollaborationRequest, FiguresChoice } from "./api";

/** The most posts whose numbers go with a request (crates/modules/collaborations/README.md). */
const POSTS_MAX = 3;
/** How much of a post's text names it in the choice. */
const EXCERPT = 40;

export const NO_FIGURES: FiguresChoice = { followers: false, postIds: [] };

type Choosing = {
  api: AccountApi;
  /** The organisation that asks, or `null` for the account itself. */
  organisation: string | null;
  figures: FiguresChoice;
  onChange: (figures: FiguresChoice) => void;
  disabled: boolean;
};

/** Lets the person choose which of their numbers go with a request. The hub counts, not the app. */
export function ChooseFigures(choosing: Choosing) {
  const intl = useIntl();
  const [open, setOpen] = useState(false);
  return (
    <>
      <PillButton
        label={intl.formatMessage({ id: "collaborations.figures.open" })}
        expanded={open}
        onPress={() => setOpen(!open)}
      />
      {open && <Offered {...choosing} />}
    </>
  );
}

function Offered({ api, organisation, figures, onChange, disabled }: Choosing) {
  const intl = useIntl();
  const theme = useTheme();
  const list = useMemo(
    () =>
      new PagedList<Extract<Post, { kind: "text" }>>(async (cursor) => {
        const page = await api.readPosts(cursor, organisation ?? undefined);
        if (!page.ok) return page;
        const { posts, nextCursor } = page.value;
        // The hub refuses a post that not everyone reads.
        const items = posts.flatMap((post) =>
          post.kind === "text" && (post.readers ?? "everyone") === "everyone" ? [post] : [],
        );
        return { ok: true, value: { items, nextCursor } };
      }),
    [api, organisation],
  );
  useEffect(() => void list.load(), [list]);
  const { postIds } = figures;
  const toggle = (id: string) =>
    postIds.includes(id) ? postIds.filter((other) => other !== id) : [...postIds, id];
  return (
    <>
      <Choices
        question={intl.formatMessage({ id: "collaborations.figures.question" })}
        description={[intl.formatMessage({ id: "collaborations.figures.means" })]}
        testID="ask-figures"
      >
        <PillButton
          label={intl.formatMessage({ id: "collaborations.figures.followers" })}
          active={figures.followers}
          variant={figures.followers ? "primary" : "outline"}
          onPress={() => onChange({ ...figures, followers: !figures.followers })}
          disabled={disabled}
        />
      </Choices>
      <Choices
        question={intl.formatMessage({ id: "collaborations.figures.posts" }, { most: POSTS_MAX })}
        testID="ask-figures-posts"
      >
        {/* A column of the whole width, in which a long name wraps. */}
        <View style={{ width: "100%", alignItems: "flex-start", gap: theme.space.sm }}>
          <PagedEntries list={list} words={WORDS} testID="ask-figures-post">
            {(post) => {
              const chosen = postIds.includes(post.id);
              return (
                <PillButton
                  label={nameOf(post)}
                  active={chosen}
                  variant={chosen ? "primary" : "outline"}
                  onPress={() => onChange({ ...figures, postIds: toggle(post.id) })}
                  disabled={disabled || (!chosen && postIds.length >= POSTS_MAX)}
                />
              );
            }}
          </PagedEntries>
        </View>
      </Choices>
    </>
  );

  function nameOf({ parts, publishedAt }: Extract<Post, { kind: "text" }>): string {
    const date = dateOf(publishedAt);
    const text = parts.flatMap((part) => (part.kind === "text" ? part.text : [])).join(" ");
    const start = excerptOf(text.replace(/\s+/g, " "), EXCERPT);
    return start === ""
      ? intl.formatMessage({ id: "collaborations.figures.postOf" }, { date })
      : intl.formatMessage({ id: "collaborations.figures.post" }, { date, text: isolate(start) });
  }
}

const WORDS = {
  loading: "timeline.loading",
  empty: "collaborations.figures.noPosts",
  rule: null,
  more: "timeline.loadMore",
  loadingMore: "timeline.loadingMore",
} as const;

/** What the sender of a request attached, for its two sides: whose count it is, from when, and a way to each post. */
export function RequestFigures({
  figures,
  sentAt,
  title,
}: {
  figures: NonNullable<CollaborationRequest["figures"]>;
  sentAt: number;
  title: string;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const { followers = null, posts } = figures;
  return (
    <View testID="request-figures" style={{ gap: theme.space.sm }}>
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "collaborations.figures.counted" }, { date: dateOf(sentAt) })}
      </Text>
      {followers !== null && (
        <Text>{intl.formatMessage({ id: "collaborations.figures.follow" }, { followers })}</Text>
      )}
      {posts.map(({ post_id, likes, views }, index) => {
        const number = index + 1;
        const { label, name } = NAMED_LABELS.openCountedPost;
        return (
          <View key={post_id} style={{ gap: theme.space.sm, alignItems: "flex-start" }}>
            <Text>
              {intl.formatMessage({ id: "collaborations.figures.seen" }, { number, likes, views })}
            </Text>
            <PillButton
              label={intl.formatMessage({ id: label })}
              name={intl.formatMessage({ id: name }, { number, title: isolate(title) })}
              {...linkTo(commentsHref(post_id))}
            />
          </View>
        );
      })}
    </View>
  );
}
