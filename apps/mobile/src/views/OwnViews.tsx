import { Text } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import type { AccountApi, SeenKind } from "../session/controller";

/**
 * How often one of the account's own posts or stories was viewed. The hub
 * answers its author alone. It is read each time the screen comes into view
 * and whenever `turn` changes. Until the hub answered there is no number, and
 * after a read that failed a sentence says so. Under a story a second one says
 * that nobody else sees the number; the page of a post says it for its likes too.
 */
export function OwnViews({
  api,
  kind,
  id,
  turn,
}: {
  api: AccountApi;
  kind: SeenKind;
  id: string;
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
    void api.readOwnViews(kind, id).then((answer) => {
      if (current) setViews(answer.ok ? answer.value : "unread");
    });
    return () => {
      current = false;
    };
  }, [api, kind, id, focused, turn]);
  if (views === null) return null;
  return (
    <>
      <Text variant="label" testID="own-views">
        {views === "unread"
          ? intl.formatMessage({ id: "views.unread" })
          : intl.formatMessage({ id: "views.count" }, { count: views })}
      </Text>
      {kind === "stories" && views !== "unread" && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "views.private" })}
        </Text>
      )}
    </>
  );
}
