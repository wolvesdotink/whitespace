import { IconButton, TextField, useTheme } from "@whitespace/ui";
import {
  type ReactNode,
  type RefObject,
  useCallback,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { commentRoomOf } from "../compose/rules";
import { useUnloadGuard } from "../compose/UnloadGuard";
import { useOneAtATime } from "../passkeys/useQuestion";
import { messageOf, type Problem } from "../session/problems";
import type { ConversationStore } from "./store";

/** With less room than this beside another button, in points, the field takes a line of its own. */
const LEAST_WIDTH = 200;

/** One action at a time, and why the last one did not do it. */
export function useAction() {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<Problem | "not_reachable" | null>(null);
  const once = useOneAtATime();
  const run = (action: () => Promise<Problem | "not_reachable" | null>) =>
    once(async () => {
      setBusy(true);
      setFailed(null);
      setFailed(await action().catch((): Problem => ({ kind: "unexpected" })));
      setBusy(false);
    });
  return { busy, failed, setFailed, run };
}

/**
 * The field of a message with its button. What stands in it stays in `store`
 * under the name `draft`. `send` gets the text and is a call of the store,
 * which empties the field and brings back what it did not write down. `over`
 * says no reason, for a screen that shows it.
 */
export function MessageField({
  ref,
  label,
  draft,
  store,
  send,
  ready = true,
  mayBeEmpty = false,
  beside,
  refused,
}: {
  ref?: RefObject<FocusTarget | null> | undefined;
  label: string;
  draft: string;
  store: ConversationStore;
  send: (text: string) => Promise<Problem | "not_reachable" | "over" | null>;
  /** Whether a text can go already. */
  ready?: boolean;
  /** Whether something else goes with the text, which can stand alone. */
  mayBeEmpty?: boolean;
  /** Another button, before the field. `busy`: the text is on its way. */
  beside?: (busy: boolean) => ReactNode;
  /** What to say of `not_reachable`. */
  refused?: ReactNode;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const field = useRef<FocusTarget>(null);
  const hold = useCallback(
    (input: FocusTarget | null) => {
      field.current = input;
      if (ref !== undefined) ref.current = input;
    },
    [ref],
  );
  const draftNow = () => store.draftOf(draft);
  const text = useSyncExternalStore(store.subscribe, draftNow, draftNow);
  const { busy, failed, setFailed, run } = useAction();
  // `UnloadGuard` asks about the words that the disk does not have yet.
  useUnloadGuard(busy);
  // Messaging protocol section 9.1: as much as a comment.
  const room = commentRoomOf(text);
  const press = () =>
    run(async () => {
      const sent = send(text);
      focus(field.current);
      const answer = await sent;
      return answer === "over" ? null : answer;
    });
  const problem = failed === "not_reachable" ? null : failed;
  const error =
    problem?.kind === "message_text"
      ? intl.formatMessage(messageOf(problem))
      : room.kind === "over"
        ? intl.formatMessage({ id: "messages.tooLong" }, { over: room.over })
        : undefined;
  return (
    <>
      {failed === "not_reachable" && refused}
      {problem !== null && problem.kind !== "message_text" && <ProblemNotice problem={problem} />}
      <View
        style={{
          flexDirection: "row",
          flexWrap: "wrap",
          alignItems: "flex-end",
          gap: theme.space.sm,
        }}
      >
        {beside?.(busy)}
        <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: LEAST_WIDTH, minWidth: 0 }}>
          <TextField
            ref={hold}
            testID="message-text"
            label={label}
            value={text}
            onChangeText={(next) => {
              store.write(draft, next);
              setFailed(null);
            }}
            multiline
            capsule
            {...(room.kind === "left" && {
              hint: intl.formatMessage({ id: "compose.left" }, { left: room.left }),
            })}
            {...(error !== undefined && { error })}
            end={
              <IconButton
                variant="primary"
                icon="send"
                label={intl.formatMessage({ id: busy ? "messages.sending" : "messages.send" })}
                disabled={
                  busy || !ready || (room.kind === "empty" && !mayBeEmpty) || room.kind === "over"
                }
                onPress={() => void press()}
              />
            }
          />
        </View>
      </View>
    </>
  );
}
