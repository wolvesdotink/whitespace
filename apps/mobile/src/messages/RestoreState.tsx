import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useRef } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { Reseal } from "../devices/Reseal";
import { KeyAct } from "../passkeys/KeyAct";
import type { AccountApi } from "../session/controller";
import { useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import type { BackupStore } from "./backup";

/** What a restore brought back and what is missing, with the way to the rest. */
export function RestoreState({ api, store }: { api: AccountApi; store: BackupStore }) {
  const intl = useIntl();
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
  const { upto, missing, earlier, unverified } = restore;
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
      </View>
      {missing !== null && missing !== "parts" && <ProblemNotice problem={missing} />}
      {unverified && say("messages.restore.unverified")}
      {earlier && say("messages.restore.earlier")}
      {missing !== null && (
        <KeyAct
          api={api}
          ask="common.tryAgain"
          why="messages.restore.wordsAgain"
          held={store.held}
          act={store.restore}
        />
      )}
      {!running && (
        <PillButton label={intl.formatMessage({ id: "devices.dismiss" })} onPress={store.dismiss} />
      )}
    </Panel>
  );
}

/** Changes the backups that an earlier key still opens to the one that counts now. */
export function EarlierBackups({
  api,
  reseal,
}: {
  api: AccountApi;
  reseal: BackupStore["reseal"];
}) {
  const intl = useIntl();
  return (
    <Panel gap="md" testID="earlier-backups">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "messages.restore.earlierTitle" })}
      </Text>
      <Text>{intl.formatMessage({ id: "messages.restore.earlierBody" })}</Text>
      <Reseal api={api} act={reseal} />
    </Panel>
  );
}
