import { Text } from "@whitespace/ui";
import { useCallback } from "react";
import { useIntl } from "react-intl";
import type { AccountApi } from "../session/controller";
import { OwnViews } from "../views/OwnViews";
import { ForMembers } from "./ForMembers";

const WORDS = {
  title: "likers.voiceTitle",
  loading: "likers.loading",
  gone: "likers.goneForMembers",
  whom: "likers.forMembers",
} as const;

/**
 * How many people like a post in the voice of an organisation, for its
 * members, and how often it was viewed, for its editors and above.
 */
export function PostLikes({
  api,
  post,
  organisation,
}: {
  api: AccountApi;
  post: string;
  organisation: string;
}) {
  const intl = useIntl();
  const read = useCallback(
    () => api.readLikers(post, null, organisation),
    [api, post, organisation],
  );
  return (
    <ForMembers testID="post-likes" words={WORDS} read={read}>
      {({ total }) => (
        <>
          <OwnViews api={api} kind="posts" id={post} organisation={organisation} />
          <Text variant="label" aria-live="polite">
            {total === 0
              ? intl.formatMessage({ id: "likers.emptyTitle" })
              : intl.formatMessage({ id: "likers.total" }, { count: total })}
          </Text>
        </>
      )}
    </ForMembers>
  );
}
