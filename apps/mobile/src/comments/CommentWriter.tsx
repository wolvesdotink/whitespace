import type { CommentState, SignedComment } from "@whitespace/crypto";
import { PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useLocales } from "expo-localization";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { commentRoomOf, deviceLanguages } from "../compose/rules";
import type { AccountApi } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";

/**
 * Where sending stands. `kept` is the comment signed for the text in the
 * field, held after a send that did not end in the hub's yes: the hub may
 * hold it, so "Try sending again" sends the same bytes, which name the
 * same comment. A change of the text drops it, and so does a refusal that
 * holds for any comment with this text (see `keepsComment`).
 */
type Sending =
  | { readonly kind: "open"; readonly problem: Problem | null; readonly kept: SignedComment | null }
  | { readonly kind: "sending" };

/**
 * Whether the signed comment is kept for the next send. It is dropped only
 * after a refusal that holds for any comment with this text under this
 * post, whatever the hub already holds: its text rules, a post that is
 * gone, a deleted account, a device the hub no longer accepts. After
 * anything else it is kept, also after a refusal of the request alone,
 * such as a clock the hub refuses: an earlier try may have reached the
 * hub, and signing anew would then make a second comment.
 */
function keepsComment(problem: Problem): boolean {
  switch (problem.kind) {
    case "comment_text":
    case "post_gone":
    case "account_deleted":
    case "device_not_accepted":
    case "not_replaceable":
      return false;
    default:
      return true;
  }
}

/** The comment being replaced, or none. */
export type Replacing = { readonly id: string; readonly text: string } | null;

/**
 * The field and the send control of the comments screen. The text lives
 * here, in memory, for as long as the screen is open. Sending signs the
 * comment on this device and sends it; while it runs, the field and the
 * control are off and the control says so. Afterwards focus goes back to
 * the field, or to the control after a failure, if it fell to the page,
 * and the announcements say what happened.
 *
 * With `replacing`, the next send names that comment in `replaces`, and a
 * sentence at the field says so. `onReplacingChange` ends the mode.
 */
export function CommentWriter({
  api,
  post,
  signal,
  replacing,
  onReplacingChange,
  onSent,
}: {
  api: AccountApi;
  post: string;
  signal: AbortSignal;
  replacing: Replacing;
  onReplacingChange: (replacing: Replacing) => void;
  onSent: (state: CommentState, replaced: boolean) => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const locales = useLocales();
  const { announcer } = storesFor(api);
  const [text, setText] = useState("");
  const [sending, setSending] = useState<Sending>({ kind: "open", problem: null, kept: null });
  const field = useRef<FocusTarget>(null);
  const fieldRef = (view: FocusTarget | null) => {
    field.current = view;
  };
  const button = useRef<FocusTarget>(null);
  const landing = useRef<FocusTarget | null>(null);
  useEffect(() => {
    if (sending.kind !== "open" || landing.current === null) return;
    refocus(landing.current);
    landing.current = null;
  }, [sending]);

  useEffect(() => {
    if (replacing === null) return;
    setText(replacing.text);
    setSending({ kind: "open", problem: null, kept: null });
    refocus(field.current);
  }, [replacing]);

  const room = commentRoomOf(text);
  const language = deviceLanguages(locales.map((locale) => locale.languageTag))[0] ?? null;

  const fail = (problem: Problem, kept: SignedComment | null) => {
    landing.current = button.current;
    setSending({ kind: "open", problem, kept });
    const { id, values } = messageOf(problem);
    announcer.say(id, values);
    if (problem.kind === "not_replaceable") onReplacingChange(null);
  };
  const send = async () => {
    if (sending.kind !== "open") return;
    let comment = sending.kept;
    if (comment === null) {
      const signed = api.signComment(post, text, language);
      if (!signed.ok) return fail(signed.problem, null);
      comment = signed.comment;
    }
    setSending({ kind: "sending" });
    const answer = await api.sendComment(comment, signal, replacing?.id);
    if (signal.aborted) return;
    if (!answer.ok) return fail(answer.problem, keepsComment(answer.problem) ? comment : null);
    const wasReplacing = replacing !== null;
    landing.current = field.current;
    setText("");
    setSending({ kind: "open", problem: null, kept: null });
    onReplacingChange(null);
    announcer.say(
      wasReplacing
        ? "comments.replaced"
        : answer.value === "published"
          ? "comments.published"
          : "comments.sent",
    );
    onSent(answer.value, wasReplacing);
  };

  const problem = sending.kind === "open" ? sending.problem : null;
  const textProblem = problem?.kind === "comment_text" ? problem : null;
  const otherProblem = problem !== null && problem.kind !== "comment_text" ? problem : null;
  const error =
    textProblem !== null
      ? intl.formatMessage(messageOf(textProblem))
      : room.kind === "over"
        ? intl.formatMessage({ id: "comments.over" }, { over: room.over })
        : undefined;
  const hint =
    room.kind === "left"
      ? intl.formatMessage({ id: "compose.left" }, { left: room.left })
      : undefined;
  const kept = sending.kind === "open" && sending.kept !== null;
  return (
    <View style={{ gap: theme.space.sm }} testID="comment-writer">
      <TextField
        ref={fieldRef}
        testID="comment-text"
        label={intl.formatMessage({ id: "comments.label" })}
        value={text}
        onChangeText={(next) => {
          setText(next);
          if (sending.kind === "open") setSending({ kind: "open", problem: null, kept: null });
        }}
        multiline
        disabled={sending.kind === "sending"}
        {...(hint !== undefined && { hint })}
        {...(error !== undefined && { error })}
      />
      {replacing !== null && (
        <View
          style={{ flexDirection: "row", alignItems: "center", gap: theme.space.sm }}
          testID="replacing-notice"
        >
          <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: 0, minWidth: 0 }}>
            <Text variant="caption" tone="muted">
              {intl.formatMessage({ id: "comments.replacing" })}
            </Text>
          </View>
          <PillButton
            testID="cancel-replace"
            label={intl.formatMessage({ id: "comments.cancelReplace" })}
            disabled={sending.kind === "sending"}
            onPress={() => onReplacingChange(null)}
          />
        </View>
      )}
      {otherProblem !== null && <ProblemNotice problem={otherProblem} testID="comment-problem" />}
      <View style={{ flexDirection: "row" }}>
        <PillButton
          ref={button}
          variant="primary"
          label={intl.formatMessage({
            id:
              sending.kind === "sending"
                ? "comments.sending"
                : kept
                  ? "comments.sendAgain"
                  : "comments.send",
          })}
          disabled={
            sending.kind === "sending" || (!kept && (room.kind === "empty" || room.kind === "over"))
          }
          onPress={() => void send()}
        />
      </View>
    </View>
  );
}
