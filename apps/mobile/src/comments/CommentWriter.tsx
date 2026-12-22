import type { CommentState, SignedComment } from "@whitespace/crypto";
import { PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useLocales } from "expo-localization";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { commentRoomOf, deviceLanguages } from "../compose/rules";
import type { AccountApi, OwnComment } from "../session/controller";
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
    case "comments_closed":
      return false;
    default:
      return true;
  }
}

/** The comment being replaced, or none. */
export type Replacing = { readonly id: string } | null;

/**
 * The text, the sending state and the comment being replaced, owned
 * together so that no effect copies one into the other. The screen calls
 * this hook and hands its return value to `CommentWriter` and to
 * `OwnComments`.
 */
export function useCommentMode(
  api: AccountApi,
  post: string,
  signal: AbortSignal,
  onSent: (state: CommentState) => void,
  onNotReplaceable: () => void,
) {
  const locales = useLocales();
  const { announcer } = storesFor(api);
  const [text, setText] = useState("");
  const [sending, setSending] = useState<Sending>({ kind: "open", problem: null, kept: null });
  const [replacing, setReplacing] = useState<Replacing>(null);
  const replacingRef = useRef<Replacing>(null);
  const field = useRef<FocusTarget>(null);
  // A callback, which takes the input as the view focus moves to.
  const fieldRef = useCallback((view: FocusTarget | null) => {
    field.current = view;
  }, []);
  const button = useRef<FocusTarget>(null);
  const landing = useRef<FocusTarget | null>(null);
  useEffect(() => {
    if (sending.kind !== "open" || landing.current === null) return;
    refocus(landing.current);
    landing.current = null;
  }, [sending]);

  // The comment carries the device's first language, as a new post does.
  const language = deviceLanguages(locales.map((locale) => locale.languageTag))[0] ?? null;

  const fail = useCallback(
    (problem: Problem, kept: SignedComment | null) => {
      if (problem.kind !== "comments_closed") {
        landing.current = button.current;
      }
      setSending({ kind: "open", problem, kept });
      const { id, values } = messageOf(problem);
      announcer.say(id, values);
      if (problem.kind === "not_replaceable") {
        setReplacing(null);
        onNotReplaceable();
      }
      if (problem.kind === "comments_closed") {
        setReplacing(null);
        replacingRef.current = null;
      }
    },
    [announcer, onNotReplaceable],
  );

  const send = useCallback(async () => {
    if (sending.kind !== "open") return;
    const room = commentRoomOf(text);
    if (room.kind === "empty" || room.kind === "over") return;
    let comment = sending.kept;
    if (comment === null) {
      const signed = api.signComment(post, text, language);
      if (!signed.ok) return fail(signed.problem, null);
      comment = signed.comment;
    }
    const sentReplaces = replacingRef.current?.id;
    setSending({ kind: "sending" });
    const answer = await api.sendComment(comment, signal, sentReplaces);
    if (signal.aborted) return;
    if (!answer.ok) {
      const replaceDrifted =
        sentReplaces !== undefined && replacingRef.current?.id !== sentReplaces;
      return fail(answer.problem, !replaceDrifted && keepsComment(answer.problem) ? comment : null);
    }
    const wasReplacing = sentReplaces !== undefined;
    landing.current = field.current;
    setText("");
    setSending({ kind: "open", problem: null, kept: null });
    setReplacing(null);
    replacingRef.current = null;
    announcer.say(
      wasReplacing
        ? answer.value === "published"
          ? "comments.published"
          : "comments.replaced"
        : answer.value === "published"
          ? "comments.published"
          : "comments.sent",
    );
    onSent(answer.value);
  }, [sending, text, api, post, language, signal, fail, announcer, onSent]);

  const replace = useCallback(
    (comment: OwnComment) => {
      if (sending.kind === "sending") return;
      if (commentRoomOf(text).kind === "empty") setText(comment.text);
      const next = { id: comment.id };
      setReplacing(next);
      replacingRef.current = next;
      setSending({ kind: "open", problem: null, kept: null });
      focus(field.current);
      announcer.say("comments.replacingAnnounce");
    },
    [sending, text, announcer],
  );

  const cancelReplace = useCallback(() => {
    setReplacing(null);
    replacingRef.current = null;
    setSending((s) => (s.kind === "open" ? { kind: "open", problem: null, kept: null } : s));
    focus(field.current);
  }, []);

  const endReplace = useCallback((id: string) => {
    if (replacingRef.current?.id !== id) return;
    setReplacing(null);
    replacingRef.current = null;
    setSending((s) => (s.kind === "open" ? { kind: "open", problem: null, kept: null } : s));
  }, []);

  const changeText = useCallback(
    (next: string) => {
      setText(next);
      if (sending.kind === "open") setSending({ kind: "open", problem: null, kept: null });
    },
    [sending],
  );

  return {
    text,
    changeText,
    sending,
    replacing,
    replace,
    cancelReplace,
    endReplace,
    send,
    fieldRef,
    button,
  };
}

/** What `useCommentMode` returns, passed to the writer and the own comments. */
export type CommentMode = ReturnType<typeof useCommentMode>;

/**
 * The field and the send control of the comments screen. The text lives
 * in `useCommentMode`, which the screen owns, for as long as the screen
 * is open. Sending signs the comment on this device and sends it; while
 * it runs, the field and the control are off and the control says so.
 * Afterwards focus goes back to the field, or to the control after a
 * failure, if it fell to the page, and the announcements say what
 * happened.
 *
 * With `replacing`, the next send names that comment in `replaces`, and a
 * sentence at the field says so. "Cancel" leaves the mode and puts focus
 * in the field.
 */
export function CommentWriter({ mode }: { mode: CommentMode }) {
  const intl = useIntl();
  const theme = useTheme();
  const { text, changeText, sending, replacing, cancelReplace, send, fieldRef, button } = mode;

  const room = commentRoomOf(text);
  // The screen's closed form says `comments_closed`. The field is on
  // screen only while comments are on, where that sentence would be false.
  const problem =
    sending.kind === "open" && sending.problem?.kind !== "comments_closed" ? sending.problem : null;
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
        onChangeText={changeText}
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
            label={intl.formatMessage({ id: "common.cancel" })}
            disabled={sending.kind === "sending"}
            onPress={cancelReplace}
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
