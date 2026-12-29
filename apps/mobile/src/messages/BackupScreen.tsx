import type { KeyFrom } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { KeyAct } from "../passkeys/KeyAct";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import type { BackupSnapshot, BackupStore } from "./backup";
import { useAction } from "./MessageField";
import { EarlierBackups, RestoreState } from "./RestoreState";
import { OpeningState, useConversations } from "./useConversations";

/**
 * What the person has to decide about the backup of this device. `words`: it
 * is on and stands still until they open the key to the account.
 */
type Open = "new" | "gone" | "words";

function openOf({ state, halt }: BackupSnapshot): Open | null {
  if (state === null) return null;
  if (state.gone) return "gone";
  if (state.on) return halt === "needs_key" ? "words" : null;
  return state.answered ? null : "new";
}

const TEXTS: Record<Open, readonly [title: MessageId, ...body: MessageId[]]> = {
  new: [
    "messages.backup.question",
    "messages.backup.what",
    "messages.backup.risk",
    "messages.backup.sees",
  ],
  gone: [
    "messages.backup.goneTitle",
    "messages.backup.gone",
    "messages.backup.what",
    "messages.backup.risk",
  ],
  words: ["messages.backup.wordsTitle", "messages.backup.stopped"],
};

/**
 * The question whether this device keeps a backup, on a page with messages:
 * once, and again if the backup is gone or needs the key to the account.
 */
export function BackupAsk({ api, store }: { api: AccountApi; store: BackupStore }) {
  const open = openOf(useSnapshot(store));
  const [said, setSaid] = useState<MessageId | null>(null);
  if (open === null) return said && <Said id={said} />;
  return <Question key={open} {...{ api, store, open }} onAnswer={setSaid} />;
}

/** What the answer did, in the place of the question, with the focus that was in it. */
function Said({ id }: { id: MessageId }) {
  const intl = useIntl();
  const view = useRef<FocusTarget>(null);
  useEffect(() => refocus(view.current), []);
  return (
    <View ref={view} tabIndex={-1} aria-live="polite" testID="backup-said">
      <Text>{intl.formatMessage({ id })}</Text>
    </View>
  );
}

/** Neither answer is chosen beforehand, and both buttons weigh the same. */
function Question({
  api,
  store,
  open,
  mayDecline = true,
  onAnswer,
}: {
  api: AccountApi;
  store: BackupStore;
  open: Open;
  mayDecline?: boolean;
  onAnswer?: (said: MessageId) => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const { busy, failed, run } = useAction();
  const [title, ...body] = TEXTS[open];
  const problem = failed === "not_reachable" ? null : failed;
  // Read also where this device can use no passkey: it says whether the device holds the key itself.
  const { passkeys } = storesFor(api);
  const holds = useSnapshot(passkeys).meta?.holdsRootKey;
  useEffect(() => void passkeys.load(), [passkeys]);
  const start = async (from: KeyFrom | null) => {
    const answer = await store.start(from);
    if (answer === null) onAnswer?.("messages.backup.saidOn");
    return answer;
  };
  const no = () =>
    run(async () => {
      const refused = await store.decline();
      if (refused === null) onAnswer?.("messages.backup.off");
      return refused;
    });
  return (
    <Panel gap="md" testID="backup-question">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: title })}
      </Text>
      {body.map((id) => (
        <Text key={id}>{intl.formatMessage({ id })}</Text>
      ))}
      {problem !== null && <ProblemNotice problem={problem} />}
      <View style={{ gap: theme.space.sm }}>
        <KeyAct
          api={api}
          ask={open === "words" ? "messages.backup.goOn" : "messages.backup.yes"}
          doing="messages.backup.starting"
          why="messages.backup.words"
          {...(open !== "words" && holds !== false && { without: () => start(null) })}
          holds={open !== "words" && holds === true}
          act={async (from) => {
            const answer = await start(from);
            return answer === "needs_key" ? { kind: "unexpected" } : answer;
          }}
        />
        {mayDecline && open !== "words" && (
          <PillButton
            label={intl.formatMessage({ id: "messages.backup.no" })}
            onPress={() => void no()}
            disabled={busy}
          />
        )}
      </View>
    </Panel>
  );
}

/** Whether this device keeps a backup, when it wrote the last one, and both changed. */
export function BackupScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const leave = useLeave("/account");
  const { store, phase, problem } = useConversations(api, null);
  const { backup } = store;
  const snapshot = useSnapshot(backup);
  const { state, halt, others, behind, restore } = snapshot;
  const ready = state !== null;
  /** What stands there once a question is answered and gone. */
  const result = useRef<FocusTarget>(null);
  const then = async <T,>(action: Promise<T | null>) => {
    const refused = await action;
    if (refused === null) focus(result.current);
    return refused;
  };
  const restoring = restore?.running === true;
  useEffect(() => {
    if (ready && !restoring) void backup.look();
  }, [backup, ready, restoring]);
  return (
    <ActionScreen testID="message-backup" back={leave}>
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "messages.backup.title" })}
      </Text>
      <OpeningState store={store} phase={phase} problem={problem} />
      <RestoreState api={api} store={backup} />
      {ready && (
        <>
          <Panel gap="lg" testID="backup-state">
            <View ref={result} tabIndex={-1} aria-live="polite">
              <Text>
                {state.on && state.writtenAt !== null
                  ? intl.formatMessage(
                      { id: "messages.backup.last" },
                      { date: dateOf(state.writtenAt) },
                    )
                  : intl.formatMessage({
                      id: state.on ? "messages.backup.none" : "messages.backup.off",
                    })}
              </Text>
            </View>
            {halt !== null && halt !== "needs_key" && <Failed problem={halt} />}
            {state.on && (
              <Delete
                ask="messages.backup.turnOff"
                question="messages.backup.turnOffConfirm"
                run={() => then(backup.turnOff())}
              />
            )}
          </Panel>
          {others === "too_new" ? (
            <Text role="alert">{intl.formatMessage({ id: "messages.backup.tooNew" })}</Text>
          ) : (
            others === "some" && (
              <Panel gap="lg" testID="backup-others">
                <Text>{intl.formatMessage({ id: "messages.backup.others" })}</Text>
                {restore === null && (
                  <KeyAct
                    api={api}
                    ask="messages.restore.bring"
                    why="messages.backup.words"
                    act={backup.restore}
                  />
                )}
                {!state.on && (
                  <Delete
                    ask="messages.backup.deleteOthers"
                    question="messages.backup.deleteOthersConfirm"
                    run={() => then(backup.deleteOthers())}
                  />
                )}
              </Panel>
            )
          )}
          {behind && <EarlierBackups api={api} reseal={(from) => then(backup.reseal(from))} />}
          {(!state.on || halt === "needs_key") && (
            <Question
              key={openOf(snapshot)}
              api={api}
              store={backup}
              open={openOf(snapshot) ?? "new"}
              mayDecline={false}
              onAnswer={() => focus(result.current)}
            />
          )}
        </>
      )}
    </ActionScreen>
  );
}

/** Why the last try wrote no backup. */
function Failed({ problem }: { problem: Problem }) {
  const intl = useIntl();
  return (
    <>
      <Text>{intl.formatMessage({ id: "messages.backup.failed" })}</Text>
      {problem.kind === "storage_full" ? (
        <Text>{intl.formatMessage({ id: "messages.backup.noRoom" })}</Text>
      ) : (
        <ProblemNotice problem={problem} />
      )}
    </>
  );
}

/** A button that deletes backups, after a question. */
function Delete({
  ask,
  question,
  run: remove,
}: {
  ask: MessageId;
  question: MessageId;
  run: () => Promise<Problem | null>;
}) {
  const intl = useIntl();
  const { busy, failed, run } = useAction();
  const asking = useConfirmation();
  const label = intl.formatMessage({ id: ask });
  if (!asking.confirming) {
    return <PillButton ref={asking.trigger} label={label} onPress={asking.ask} />;
  }
  return (
    <Confirm
      question={intl.formatMessage({ id: question })}
      confirmLabel={label}
      cancelLabel={intl.formatMessage({ id: "common.cancel" })}
      inScroll
      busy={busy}
      refused={failed !== null && failed !== "not_reachable" && <ProblemNotice problem={failed} />}
      onConfirm={() =>
        void run(async () => {
          const refused = await remove();
          if (refused === null) asking.close();
          return refused;
        })
      }
      onCancel={asking.cancel}
    />
  );
}
