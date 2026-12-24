import { Text } from "@whitespace/ui";
import { useCallback } from "react";
import { useIntl } from "react-intl";
import type { AccountApi } from "../session/controller";
import { ForMembers } from "./ForMembers";

const WORDS = {
  title: "views.storyTitle",
  loading: "likers.loading",
  gone: "views.storyGone",
  whom: "views.forEditors",
} as const;

/**
 * How often a story in the voice of an organisation was viewed, for its
 * editors and above. On a page of its own, since the viewer reads the stories
 * unsigned and a signed request beside that read would name the reader.
 */
export function StoryViews({
  api,
  story,
  organisation,
}: {
  api: AccountApi;
  story: string;
  organisation: string;
}) {
  const intl = useIntl();
  const read = useCallback(
    () => api.readOwnViews("stories", story, organisation),
    [api, story, organisation],
  );
  return (
    <ForMembers testID="story-views" words={WORDS} read={read}>
      {(count) => (
        <Text variant="label" aria-live="polite">
          {intl.formatMessage({ id: "views.count" }, { count })}
        </Text>
      )}
    </ForMembers>
  );
}
