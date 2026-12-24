import { Text } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import type { AccountApi, SeenKind } from "../session/controller";

/**
 * How often one of the account's own posts or stories was viewed, or a post
 * by `organisation`. The hub answers its author alone, and for an organisation
 * its editors, admins and owners. It is read each time the screen comes into view
 * and whenever `turn` changes. Until the hub answered there is no number, and
 * after a read that failed a sentence says so. A second one says who sees the
 * number; the page of an own post says it for its likes too.
 */
export function OwnViews({
  api,
  kind,
  id,
  organisation,
  turn,
}: {
  api: AccountApi;
  kind: SeenKind;
  id: string;
  organisation?: string;
  turn?: unknown;
}) {
  const intl = useIntl();
  const focused = useIsFocused();
  // `null` before the first answer and for what is not the account's.
  const [views, setViews] = useState<number | null | "unread">(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `turn` starts a new read.
  useEffect(() => {
    if (!focused) return;
    let current = true;
    void api.readOwnViews(kind, id, organisation).then((answer) => {
      if (current) setViews(answer.ok ? answer.value : "unread");
    });
    return () => {
      current = false;
    };
  }, [api, kind, id, organisation, focused, turn]);
  if (views === null) return null;
  const whom =
    organisation !== undefined ? "views.forEditors" : kind === "stories" ? "views.private" : null;
  return (
    <>
      <Text variant="label" testID="own-views">
        {views === "unread"
          ? intl.formatMessage({ id: "views.unread" })
          : intl.formatMessage({ id: "views.count" }, { count: views })}
      </Text>
      {whom !== null && views !== "unread" && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: whom })}
        </Text>
      )}
    </>
  );
}
