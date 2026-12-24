import { Text } from "@whitespace/ui";
import { Stack } from "expo-router";
import { useCallback } from "react";
import { useIntl } from "react-intl";
import type { AccountApi, SeenKind } from "../session/controller";
import { OwnViews } from "../views/OwnViews";
import { ForMembers } from "./ForMembers";

const WORDS = {
  posts: {
    title: "likers.voiceTitle",
    loading: "likers.loading",
    gone: "likers.goneForMembers",
    whom: "likers.forMembers",
    none: "likers.emptyTitle",
    total: "likers.total",
  },
  stories: {
    title: "storyLikers.voiceTitle",
    loading: "likers.loading",
    gone: "storyLikers.goneForMembers",
    whom: "storyLikers.forMembers",
    none: "storyLikers.emptyTitle",
    total: "storyLikers.total",
  },
} as const;

/**
 * How many people like a post or a story in the voice of an organisation, for
 * its members, and how often it was viewed, for its editors and above. On a
 * page of its own, since the page and the viewer read what they show
 * unsigned, and a signed request beside that read would name the reader.
 */
export function VoiceNumbers({
  api,
  kind,
  id,
  organisation,
}: {
  api: AccountApi;
  kind: SeenKind;
  id: string;
  organisation: string;
}) {
  const intl = useIntl();
  const words = WORDS[kind];
  const read = useCallback(
    () =>
      kind === "posts"
        ? api.readLikers(id, null, organisation)
        : api.readStoryLikers(id, null, organisation),
    [api, kind, id, organisation],
  );
  return (
    <>
      <Stack.Screen options={{ title: intl.formatMessage({ id: words.title }) }} />
      <ForMembers testID="voice-numbers" words={words} read={read}>
        {({ total }) => (
          <>
            <OwnViews api={api} kind={kind} id={id} organisation={organisation} />
            <Text variant="label" aria-live="polite">
              {total === 0
                ? intl.formatMessage({ id: words.none })
                : intl.formatMessage({ id: words.total }, { count: total })}
            </Text>
          </>
        )}
      </ForMembers>
    </>
  );
}
