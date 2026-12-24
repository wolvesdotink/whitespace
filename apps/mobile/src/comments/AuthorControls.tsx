import { Notice, PillButton } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { Choices } from "../components/Choices";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLinkTo } from "../navigation/useLinkTo";
import { hiddenCommentsHref } from "../people/routes";
import type { AccountApi, CommentsFrom } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";

/**
 * Where the last change stands, with what it asked for: "Try again" asks for
 * the same, and focus goes back to that choice.
 */
type Switching =
  | { readonly kind: "idle" }
  | { readonly kind: "running" | "done" | "gone"; readonly asked: CommentsFrom }
  | { readonly kind: "failed"; readonly problem: Problem; readonly asked: CommentsFrom };

/** What a post can be set to, with what says so once the hub took it. */
export const COMMENTS_FROM = [
  { from: "everyone", label: "comments.fromEveryone", now: "comments.nowEveryone" },
  { from: "followers", label: "comments.fromFollowers", now: "comments.nowFollowers" },
  { from: "nobody", label: "comments.fromNobody", now: "comments.nowNobody" },
] as const;

/**
 * What the post's author has above the comments: the link to the ones they
 * hid, and whose comments the post takes. `onChanged` gets the new choice
 * once the hub took it.
 */
export function AuthorControls({
  api,
  post,
  from,
  onChanged,
  signal,
}: {
  api: AccountApi;
  post: string;
  from: CommentsFrom;
  onChanged: (from: CommentsFrom) => void;
  signal: AbortSignal;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { announcer } = storesFor(api);
  const [switching, setSwitching] = useState<Switching>({ kind: "idle" });
  const chosen = useRef<FocusTarget>(null);
  // The browser drops the focus of a disabled button, and that of "Try
  // again" when its notice leaves: it goes back to the choice.
  useEffect(() => {
    if (switching.kind !== "idle" && switching.kind !== "running") refocus(chosen.current);
  }, [switching]);
  // A request whose answer was lost may have reached the hub: once the
  // list says what it asked for, nothing is left to try again.
  useEffect(() => {
    if (switching.kind === "failed" && switching.asked === from) {
      setSwitching({ kind: "done", asked: from });
    }
  }, [switching, from]);
  const choose = async ({ from: asked, now }: (typeof COMMENTS_FROM)[number]) => {
    setSwitching({ kind: "running", asked });
    const answer = await api.setCommentsFrom(post, asked);
    if (signal.aborted) return;
    if (!answer.ok) {
      setSwitching({ kind: "failed", problem: answer.problem, asked });
      return;
    }
    setSwitching({ kind: answer.value, asked });
    if (answer.value === "gone") return;
    onChanged(asked);
    announcer.say(now);
  };
  return (
    <>
      <View style={{ flexDirection: "row" }}>
        <PillButton
          testID="hidden-comments-link"
          label={intl.formatMessage({ id: "comments.hiddenTitle" })}
          {...linkTo(hiddenCommentsHref(post))}
        />
      </View>
      <Choices testID="comments-from" question={intl.formatMessage({ id: "comments.from" })}>
        {COMMENTS_FROM.map((choice) => (
          <PillButton
            key={choice.from}
            {...(switching.kind !== "idle" && switching.asked === choice.from && { ref: chosen })}
            testID={`comments-from-${choice.from}`}
            label={intl.formatMessage({ id: choice.label })}
            variant={from === choice.from ? "primary" : "outline"}
            active={from === choice.from}
            disabled={switching.kind === "running"}
            onPress={() => {
              if (from !== choice.from) void choose(choice);
            }}
          />
        ))}
      </Choices>
      {switching.kind === "failed" && (
        <ProblemNotice
          testID="toggle-problem"
          problem={switching.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => {
              const again = COMMENTS_FROM.find((choice) => choice.from === switching.asked);
              if (again !== undefined) void choose(again);
            },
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
