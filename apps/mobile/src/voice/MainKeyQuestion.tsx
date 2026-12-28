import type { HeldKeys } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { type RefObject, useState } from "react";
import { useIntl } from "react-intl";
import { type FocusTarget, focus } from "../components/focus";
import type { Change } from "../members/useChange";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { CompareMainKey } from "./CompareMainKey";

/**
 * Asks whether the new main key of an organisation is its own, after one took
 * the place of a lost one without the word of the old one: what changed, when,
 * and what to compare. If another main key comes while the person compares, it
 * says so, and the answers wait until they asked for the new code.
 */
export function MainKeyQuestion({
  api,
  id,
  from,
  website,
  asked,
  change,
  start,
  onDone,
  onAgreed,
}: {
  api: AccountApi;
  id: string;
  from: string;
  /** The website that Whitespace names for the organisation, if it does. */
  website: string | null;
  asked: NonNullable<HeldKeys["asked"]>;
  change: Change;
  /** Takes the focus after an answer, since the pressed button leaves. */
  start: RefObject<FocusTarget | null>;
  onDone: () => Promise<unknown>;
  onAgreed?: () => void;
}) {
  const intl = useIntl();
  const { announcer, feed } = storesFor(api);
  const { code } = asked;
  const [again, setAgain] = useState(false);
  /** The code that the person saw here. */
  const [seen, setSeen] = useState(code);
  const say = (message: MessageId) =>
    intl.formatMessage({ id: message }, { from, date: dateOf(asked.replacedAt) });
  const finish = (said: MessageId | null) => {
    if (said !== null) announcer.say(said, { from });
    focus(start.current);
    void onDone();
  };
  const compare = () => {
    setSeen(code);
    setAgain(true);
    focus(start.current);
  };
  const agree = () =>
    change.run(
      () => api.voice.agree(id, code),
      (agreed) => {
        // After a `false` the page shows what counts by now.
        finish(agreed ? "mainKey.agreed" : null);
        if (!agreed) return;
        // What needed the new main key shows from the next read on.
        feed.markStale();
        onAgreed?.();
      },
    );
  const decline = () =>
    change.run(
      () => api.voice.decline(id),
      () => {
        setAgain(false);
        finish("mainKey.stays");
      },
    );
  return (
    <Panel gap="md" testID="main-key-question">
      <Text variant="title" level={2}>
        {say("mainKey.question")}
      </Text>
      <Text>{say("mainKey.happened")}</Text>
      {seen !== code || (asked.declined && !again) ? (
        <>
          {seen !== code ? (
            <Text role="alert">{say("mainKey.anotherCode")}</Text>
          ) : (
            <Text>{say("mainKey.declined")}</Text>
          )}
          <PillButton
            label={say(seen !== code ? "mainKey.compareNew" : "mainKey.compareAgain")}
            onPress={compare}
            disabled={change.busy}
          />
        </>
      ) : (
        <>
          <Text>{say("mainKey.compare")}</Text>
          <CompareMainKey code={code} from={from} website={website} />
          <Text>{say("mainKey.untilThen")}</Text>
          <PillButton
            label={say("mainKey.sameCode")}
            onPress={() => void agree()}
            disabled={change.busy}
          />
          <PillButton
            label={say("mainKey.otherCode")}
            onPress={() => void decline()}
            disabled={change.busy}
          />
        </>
      )}
    </Panel>
  );
}
