import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLinkTo } from "../navigation/useLinkTo";
import { PhraseField } from "../onboarding/PhraseField";
import { messageOf } from "../session/problems";
import { useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import type { BackupStore } from "./backup";
import { useAction } from "./MessageField";
import { MESSAGE_BACKUP_PATH } from "./routes";

/**
 * What a restore brought back and what is missing, with the way to the rest.
 * `linked`: also the way to the page of the backup, for another page.
 */
export function RestoreState({ store, linked }: { store: BackupStore; linked: boolean }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { restore } = useSnapshot(store);
  const running = restore?.running === true;
  const view = useRef<FocusTarget>(null);
  const was = useRef(running);
  useEffect(() => {
    // The button that started it is gone.
    if (was.current !== running) refocus(view.current);
    was.current = running;
  }, [running]);
  if (restore === null) return null;
  const { upto, missing, earlier, unverified, leftBehind = false } = restore;
  const say = (id: MessageId) => <Text>{intl.formatMessage({ id })}</Text>;
  return (
    <Panel gap="md" testID="restore">
      <View ref={view} tabIndex={-1} aria-live="polite">
        {upto === null ? (
          running && say("messages.restore.running")
        ) : (
          <Text>
            {intl.formatMessage(
              { id: running ? "messages.restore.runningUpTo" : "messages.restore.upTo" },
              { date: dateOf(upto) },
            )}
          </Text>
        )}
        {missing !== null && say("messages.restore.missing")}
        {leftBehind && say("messages.restore.leftBehind")}
      </View>
      {missing !== null && missing !== "parts" && <ProblemNotice problem={missing} />}
      {unverified && say("messages.restore.unverified")}
      {earlier && say("messages.restore.earlier")}
      {earlier && linked && (
        <PillButton
          label={intl.formatMessage({ id: "messages.backup.link" })}
          {...linkTo(MESSAGE_BACKUP_PATH)}
        />
      )}
      {missing !== null && (
        <BringBack store={store} ask="common.tryAgain" why="messages.restore.wordsAgain" />
      )}
      {!running && (
        <PillButton label={intl.formatMessage({ id: "devices.dismiss" })} onPress={store.dismiss} />
      )}
    </Panel>
  );
}

/** Brings the messages back, and asks for the recovery phrase first if the app has let go of it. */
export function BringBack({
  store,
  ask,
  why,
}: {
  store: BackupStore;
  /** What the button says. */
  ask: MessageId;
  /** Why it takes the words. */
  why: MessageId;
}) {
  const intl = useIntl();
  const [phrase, setPhrase] = useState<string | null>(null);
  const { busy, failed, setFailed, run } = useAction();
  const press = () =>
    run(async () => {
      if (phrase !== null) return store.restore(phrase);
      if (!store.again()) setPhrase("");
      return null;
    });
  const error = failed === null || failed === "not_reachable" ? null : messageOf(failed);
  return (
    <>
      {phrase !== null && (
        <>
          <Text role="alert">{intl.formatMessage({ id: why })}</Text>
          <PhraseField
            value={phrase}
            onChangeText={(next) => {
              setPhrase(next);
              setFailed(null);
            }}
            disabled={busy}
            {...(error !== null && { error: intl.formatMessage({ id: error.id }, error.values) })}
          />
        </>
      )}
      <PillButton
        label={intl.formatMessage({ id: ask })}
        onPress={() => void press()}
        disabled={busy || phrase?.trim() === ""}
      />
    </>
  );
}

/** Changes the backups that only the words from before open to the words that count now. */
export function EarlierWords({ store }: { store: BackupStore }) {
  const intl = useIntl();
  const [words, setWords] = useState({ old: "", fresh: "" });
  const [wrong, setWrong] = useState<Awaited<ReturnType<BackupStore["reseal"]>>>(null);
  const { busy, run } = useAction();
  const field = (which: "old" | "fresh", label: MessageId) => {
    const at = which === "old" ? "old" : "new";
    const error = wrong !== null && wrong.which === at ? messageOf(wrong.problem) : null;
    return (
      <PhraseField
        label={intl.formatMessage({ id: label })}
        value={words[which]}
        onChangeText={(next) => {
          setWords({ ...words, [which]: next });
          setWrong(null);
        }}
        disabled={busy}
        {...(error !== null && { error: intl.formatMessage({ id: error.id }, error.values) })}
      />
    );
  };
  return (
    <Panel gap="md" testID="earlier-words">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "messages.restore.earlierTitle" })}
      </Text>
      <Text>{intl.formatMessage({ id: "messages.restore.earlierBody" })}</Text>
      {field("old", "messages.restore.oldWords")}
      {field("fresh", "messages.restore.newWords")}
      {wrong !== null && wrong.which === null && <ProblemNotice problem={wrong.problem} />}
      <PillButton
        label={intl.formatMessage({ id: busy ? "replace.resealing" : "replace.reseal" })}
        onPress={() =>
          void run(async () => {
            setWrong(await store.reseal(words));
            return null;
          })
        }
        disabled={busy || words.old.trim() === "" || words.fresh.trim() === ""}
      />
    </Panel>
  );
}
