import type { SignedComment } from "@whitespace/crypto";
import { IconButton, Notice, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useLocales } from "expo-localization";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { commentRoomOf, deviceLanguages } from "../compose/rules";
import { useUnloadGuard } from "../compose/UnloadGuard";
import type { AccountApi, OwnComment } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { NO_WORDS } from "../state/keptWords";

/** One send: the signed comment, and the comment the hub deletes for it. */
type Request = { readonly comment: SignedComment; readonly replaces: string | undefined };

/**
 * Where sending stands. `kept` is the request signed for the text in the
 * field, held after a send that did not end in the hub's yes: the hub may
 * hold its comment, so "Try sending again" sends the same bytes with the
 * same `replaces`, also when replacing ended meanwhile. A change of the
 * text drops it, and so does a refusal that holds for any comment with
 * this text (see `keepsComment`).
 */
type Sending =
  | { readonly kind: "open"; readonly problem: Problem | null; readonly kept: Request | null }
  | { readonly kind: "sending" };

const OPEN: Sending = { kind: "open", problem: null, kept: null };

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
    case "followers_only":
    case "comment_not_allowed":
    case "comment_deleted":
      return false;
    default:
      return true;
  }
}

/**
 * The text, the sending state and the id of the comment being replaced,
 * owned together so that no effect copies one into the other. The screen calls
 * this hook and hands its return value to `CommentWriter` and to
 * `OwnComments`.
 */
export function useCommentMode(
  api: AccountApi,
  post: string,
  signal: AbortSignal,
  onSent: (id: string) => void,
  onNotReplaceable: () => void,
) {
  const locales = useLocales();
  const { announcer, kept } = storesFor(api);
  const name = `comment:${post}`;
  const [text, setText] = useState(() => kept.read(name).text);
  // The words `replace` put in the field, which a reload does not lose.
  const [given, setGiven] = useState("");
  /** Whether the field holds words the person wrote, which closing the tab would lose. */
  const unsent = text.trim() !== "" && text !== given;
  useUnloadGuard(unsent);
  const [sending, setSending] = useState<Sending>(OPEN);
  /** The hub may take these words, or have them, without an answer here. */
  const mayArrive = sending.kind === "sending" || sending.kept !== null;
  /** The person left, or the app ended, before the answer to these words. */
  const [cutOff, setCutOff] = useState(() => kept.read(name).sent !== null);
  const maybe = mayArrive || cutOff;
  useEffect(
    () => kept.keep(name, unsent ? { ...NO_WORDS, text, sent: maybe ? "maybe" : null } : NO_WORDS),
    [kept, name, text, unsent, maybe],
  );
  const [replacing, setReplacing] = useState<string | null>(null);
  const [faults, setFaults] = useState(0);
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
    (problem: Problem, kept: Request | null) => {
      if (problem.kind !== "comments_closed") landing.current = button.current;
      setSending({ kind: "open", problem, kept });
      setFaults((count) => count + 1);
      // Any other problem shows at the field as an alert, which says it.
      if (problem.kind === "comments_closed") announcer.say(messageOf(problem).id);
      // `comment_deleted` to a replacement says that the hub took it once,
      // and the replaced comment went then.
      if (problem.kind === "not_replaceable" || problem.kind === "comment_deleted") {
        setReplacing(null);
        onNotReplaceable();
      }
    },
    [announcer, onNotReplaceable],
  );

  const send = useCallback(async () => {
    if (sending.kind !== "open") return;
    const room = commentRoomOf(text);
    if (room.kind === "empty" || room.kind === "over") return;
    let request = sending.kept;
    if (request === null) {
      const signed = api.signComment(post, text, language);
      if (!signed.ok) return fail(signed.problem, null);
      request = { comment: signed.comment, replaces: replacing ?? undefined };
    }
    setSending({ kind: "sending" });
    setCutOff(false);
    // Leaving does not stop it: the hub may have the comment already.
    const answer = await api.sendComment(request.comment, request.replaces);
    if (signal.aborted) {
      const words = kept.read(name);
      const open = !answer.ok && keepsComment(answer.problem);
      if (words.text === text && !open)
        kept.keep(name, answer.ok ? NO_WORDS : { ...words, sent: null });
      return;
    }
    if (!answer.ok) return fail(answer.problem, keepsComment(answer.problem) ? request : null);
    landing.current = field.current;
    setText("");
    setSending(OPEN);
    setReplacing(null);
    announcer.say(request.replaces !== undefined ? "comments.replaced" : "comments.sent");
    onSent(request.comment.commentIdText);
  }, [sending, text, replacing, api, post, language, signal, fail, announcer, onSent, kept, name]);

  /** Drops the problem and the kept request, unless a send runs. */
  const reset = useCallback(
    () => setSending((current) => (current.kind === "open" ? OPEN : current)),
    [],
  );

  const replace = useCallback(
    (comment: OwnComment) => {
      setText((current) => (commentRoomOf(current).kind === "empty" ? comment.text : current));
      setGiven(comment.text);
      setReplacing(comment.id);
      reset();
      focus(field.current);
      announcer.say("comments.replacingAnnounce");
    },
    [reset, announcer],
  );

  const cancelReplace = useCallback(() => {
    setReplacing(null);
    reset();
    focus(field.current);
  }, [reset]);

  /** Ends replacing `id`, because it left or changed. A kept request stays: the hub may hold it. */
  const endReplace = useCallback(
    (id: string) => setReplacing((current) => (current === id ? null : current)),
    [],
  );

  const changeText = useCallback(
    (next: string) => {
      setText(next);
      reset();
    },
    [reset],
  );

  return {
    text,
    cutOff,
    changeText,
    sending,
    faults,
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
 * in `useCommentMode`, which the screen owns, and in `KeptWords`, where it
 * waits for the person to come back to the post. Sending signs
 * the comment on this device and sends it; while it runs, the field and the
 * control are off and the control says so. Afterwards focus goes back to
 * the field, or to the control after a failure, if it fell to the page, and
 * the announcements say what happened.
 *
 * With `replacing`, the next send names that comment in `replaces`, and a
 * sentence at the field says so. "Cancel" leaves the mode and puts focus
 * in the field.
 */
export function CommentWriter({ mode }: { mode: CommentMode }) {
  const intl = useIntl();
  const theme = useTheme();
  const { text, changeText, sending, faults, replacing, cancelReplace, send, fieldRef, button } =
    mode;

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
      {mode.cutOff && <Notice text={intl.formatMessage({ id: "cutOff.comment" })} />}
      {otherProblem !== null && <ProblemNotice problem={otherProblem} testID="comment-problem" />}
      <TextField
        ref={fieldRef}
        testID="comment-text"
        label={intl.formatMessage({ id: "comments.label" })}
        value={text}
        onChangeText={changeText}
        multiline
        capsule
        disabled={sending.kind === "sending"}
        {...(hint !== undefined && { hint })}
        {...(error !== undefined && { error, errorKey: faults })}
        end={
          <IconButton
            ref={button}
            variant="primary"
            icon="send"
            label={intl.formatMessage({
              id:
                sending.kind === "sending"
                  ? "comments.sending"
                  : kept
                    ? "comments.sendAgain"
                    : "comments.send",
            })}
            disabled={
              sending.kind === "sending" ||
              (!kept && (room.kind === "empty" || room.kind === "over"))
            }
            onPress={() => void send()}
          />
        }
      />
    </View>
  );
}
