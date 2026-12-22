import { Notice, PillButton, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLinkTo } from "../navigation/useLinkTo";
import { hiddenCommentsHref } from "../people/routes";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";

/**
 * Where the switch stands. `failed` holds what the request asked
 * for, so "Try again" asks for the same.
 */
type Switching =
  | { readonly kind: "idle" | "running" | "done" | "gone" }
  | { readonly kind: "failed"; readonly problem: Problem; readonly closed: boolean };

/**
 * What the post's author has above the comments: the link to the ones they
 * hid, and the switch that turns comments off and on again. `onClosed`
 * gets the new state once the hub took it.
 */
export function AuthorControls({
  api,
  post,
  closed,
  onClosed,
  signal,
}: {
  api: AccountApi;
  post: string;
  closed: boolean;
  onClosed: (closed: boolean) => void;
  signal: AbortSignal;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const { announcer } = storesFor(api);
  const [switching, setSwitching] = useState<Switching>({ kind: "idle" });
  const toggle = useRef<FocusTarget>(null);
  // The browser drops the focus of a disabled button, and that of "Try
  // again" when its notice leaves: it goes back to the switch.
  useEffect(() => {
    if (switching.kind !== "idle" && switching.kind !== "running") refocus(toggle.current);
  }, [switching]);
  // A request whose answer was lost may have reached the hub: once the
  // list says what it asked for, nothing is left to try again.
  useEffect(() => {
    if (switching.kind === "failed" && switching.closed === closed) setSwitching({ kind: "done" });
  }, [switching, closed]);
  const setClosed = async (next: boolean) => {
    setSwitching({ kind: "running" });
    const answer = await api.setCommentsClosed(post, next);
    if (signal.aborted) return;
    if (!answer.ok) {
      setSwitching({ kind: "failed", problem: answer.problem, closed: next });
      return;
    }
    setSwitching({ kind: answer.value });
    if (answer.value === "gone") return;
    onClosed(next);
    announcer.say(next ? "comments.turnedOff" : "comments.turnedOn");
  };
  return (
    <>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        <PillButton
          testID="hidden-comments-link"
          label={intl.formatMessage({ id: "comments.hiddenTitle" })}
          {...linkTo(hiddenCommentsHref(post))}
        />
        <PillButton
          ref={toggle}
          testID="toggle-closed"
          label={intl.formatMessage({ id: closed ? "comments.turnOn" : "comments.turnOff" })}
          active={closed}
          disabled={switching.kind === "running"}
          onPress={() => void setClosed(!closed)}
        />
      </View>
      {switching.kind === "failed" && (
        <ProblemNotice
          testID="toggle-problem"
          problem={switching.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void setClosed(switching.closed),
          }}
        />
      )}
      {switching.kind === "gone" && (
        <Notice
          testID="toggle-problem"
          text={intl.formatMessage({ id: "comments.hiddenPostGone" })}
        />
      )}
    </>
  );
}
