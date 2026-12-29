import type { KeyFrom } from "@whitespace/crypto";
import { Text } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { useNewUntil } from "../money/NewDevice";
import { KeyAct } from "../passkeys/KeyAct";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { dateOf } from "../statements/sentences";

/**
 * Changes the backups that an earlier key still opens to the one that counts
 * now. The hub lets no new device change those of others, so there stands from
 * when it can in place of the button.
 */
export function Reseal({
  api,
  held,
  act,
}: {
  api: AccountApi;
  /** The words of the last try, if the app still has them. */
  held?: () => string | null;
  /** `behind`: some could not be changed. */
  act: (from: KeyFrom | null) => Promise<Problem | "behind" | null>;
}) {
  const intl = useIntl();
  const newUntil = useNewUntil(api);
  const [stillBehind, setStillBehind] = useState(false);
  if (newUntil !== null) {
    return (
      <Text>{intl.formatMessage({ id: "replace.resealFrom" }, { date: dateOf(newUntil) })}</Text>
    );
  }
  return (
    <>
      {stillBehind && <Text role="alert">{intl.formatMessage({ id: "replace.stillBehind" })}</Text>}
      <KeyAct
        api={api}
        ask="replace.reseal"
        doing="replace.resealing"
        why="messages.backup.words"
        {...(held && { held })}
        act={async (from) => {
          setStillBehind(false);
          const answer = await act(from);
          setStillBehind(answer === "behind");
          return answer === "behind" ? null : answer;
        }}
      />
    </>
  );
}
