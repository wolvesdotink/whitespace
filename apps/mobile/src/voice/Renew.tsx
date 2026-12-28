import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import type { Change } from "../members/useChange";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";

/**
 * Puts what the devices need to post as an organisation out of use for
 * everybody who should not have it any more, on the device of an owner that
 * can shut others out. It shows where the hub knows of a loss, `since` a day,
 * where a renewal broke off, and `always` on a page that leads to it or on a
 * device that has the main key and cannot post.
 */
export function Renew({
  api,
  id,
  from,
  since,
  begun,
  can,
  always = false,
  change,
  onDone,
}: {
  api: AccountApi;
  id: string;
  from: string;
  since: number | null;
  /** Whether a renewal broke off on this device. */
  begun: boolean;
  /** Whether this device can renew. */
  can: boolean;
  always?: boolean;
  change: Change;
  onDone: () => Promise<unknown>;
}) {
  const intl = useIntl();
  const { announcer } = storesFor(api);
  const [ended, setEnded] = useState<"done" | "other_owner" | null>(null);
  const { confirming, ask, cancel, close, trigger } = useConfirmation(id);
  // The hub counts the days in UTC.
  const date = intl.formatDate((since ?? 0) * 1000, { dateStyle: "long", timeZone: "UTC" });
  const say = (message: MessageId) => intl.formatMessage({ id: message }, { from, date });
  const renew = async () => {
    const send = () => api.voice.replace(id);
    const done = await change.run(send, (made) => {
      setEnded(made);
      if (made === "done") announcer.say("voice.renewed");
      close();
      void onDone();
    });
    if (!done) await onDone();
  };
  const label = say(begun ? "voice.renewGoOn" : "voice.renew");
  // The page that always offers it shows no other sign that it is done.
  const said = ended !== null && (
    <Text>{say(ended === "done" ? "voice.renewed" : "voice.renewOther")}</Text>
  );
  if (!always && since === null && !begun) return said;
  return (
    <>
      {said}
      {since !== null && <Text>{say("voice.due")}</Text>}
      {!can && <Text>{say("voice.renewElsewhere")}</Text>}
      {can && begun && <Text>{say("voice.renewBroke")}</Text>}
      {can &&
        (confirming ? (
          <Confirm
            question={say("voice.renewConfirm")}
            confirmLabel={label}
            cancelLabel={say("common.cancel")}
            onConfirm={() => void renew()}
            onCancel={cancel}
            busy={change.busy}
            inScroll
          />
        ) : (
          <PillButton ref={trigger} label={label} onPress={ask} disabled={change.busy} />
        ))}
    </>
  );
}
