import { Notice } from "@whitespace/ui";
import { useEffect, useState } from "react";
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
  const [known, setKnown] = useState<"yes" | "no" | null>(null);
  useEffect(() => {
    if (!OWN_COMPUTER_OPEN) return;
    let live = true;
    setKnown(null);
    void api.readNode(organisation ?? undefined).then((read) => {
      if (!live) return;
      if (read.ok) setKnown(read.value === null ? null : "yes");
      else if (organisation !== null) setKnown("no");
    });
    return () => {
      live = false;
    };
  }, [api, organisation]);
  if (known === null) return null;
  return (
    <Notice
      testID="compose-recording-computer"
      size="caption"
      text={intl.formatMessage({ id: "compose.recording.computer" }, { known })}
    />
  );
}
