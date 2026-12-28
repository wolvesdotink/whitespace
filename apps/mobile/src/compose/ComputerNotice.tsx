import { Notice } from "@whitespace/ui";
import { useFocusEffect } from "expo-router";
import { useCallback, useState } from "react";
import { useIntl } from "react-intl";
import { OWN_COMPUTER_OPEN } from "../node/open";
import type { AccountApi } from "../session/controller";

/**
 * Says beside a video or a recording, before it is sent, where it waits and
 * goes if the account it is published by keeps its files on a computer. An
 * editor cannot read whether an organisation has one, and reads "if".
 */
export function ComputerNotice({
  api,
  organisation,
}: {
  api: Pick<AccountApi, "readNode">;
  organisation: string | null;
}) {
  const intl = useIntl();
  const [read, setRead] = useState<{ of: string | null; known: "yes" | "no" | null } | null>(null);
  // Again each time the screen comes back: the person can have connected or disconnected one meanwhile.
  useFocusEffect(
    useCallback(() => {
      if (!OWN_COMPUTER_OPEN) return;
      let live = true;
      void api.readNode(organisation ?? undefined).then((node) => {
        if (!live) return;
        const unread = organisation === null ? null : "no";
        const known = node.ok ? (node.value === null ? null : "yes") : unread;
        setRead({ of: organisation, known });
      });
      return () => {
        live = false;
      };
    }, [api, organisation]),
  );
  const known = read?.of === organisation ? read.known : null;
  if (known === null) return null;
  return (
    <Notice
      testID="compose-recording-computer"
      size="caption"
      text={intl.formatMessage({ id: "compose.recording.computer" }, { known })}
    />
  );
}
