import { PillButton } from "@whitespace/ui";
import { useEffect, useRef } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useAction } from "../messages/MessageField";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { NoticePanel } from "./NoticePanel";

/**
 * That somebody asked by mail to take over the account, with the way to stop
 * it, and after a stop what to do now. The stop asks for no key and no
 * question: a mistake costs whoever asked 14 more days, and a wait costs the
 * account.
 */
export function TakeoverNotice({
  api,
  isMine,
}: {
  api: AccountApi;
  /** Puts this one away on this device until the hub's next reminder. `null` where the page always shows it. */
  isMine: (() => void) | null;
}) {
  const intl = useIntl();
  const { devices, takeover } = storesFor(api);
  const { running, stopped } = useSnapshot(takeover);
  const { busy, failed, run } = useAction();
  const view = useRef<FocusTarget>(null);
  const pressed = useRef(false);
  useEffect(() => {
    // The button that was pressed is gone.
    if (stopped && pressed.current) refocus(view.current);
  }, [stopped]);
  const stop = () =>
    run(async () => {
      pressed.current = true;
      const problem = await takeover.stop();
      // Somebody blocked this device meanwhile, and the devices say so.
      if (problem?.kind === "device_paused" || problem?.kind === "device_not_accepted") {
        void devices.refresh();
      }
      return problem;
    });
  if (running === null && !stopped) return null;
  const say = (id: "stop.stopped" | "stop.mailbox" | "wayBack.lostMailbox" | "wayBack.help") =>
    intl.formatMessage({ id });
  return (
    <View ref={view} tabIndex={-1} testID="takeover">
      {running === null ? (
        <NoticePanel
          sentence={say("stop.stopped")}
          help={`${say("stop.mailbox")} ${say("wayBack.lostMailbox")}`}
        >
          <PillButton
            label={intl.formatMessage({ id: "replace.done" })}
            onPress={takeover.dismiss}
          />
        </NoticePanel>
      ) : (
        <NoticePanel
          sentence={intl.formatMessage(
            { id: dateOf(running.opens_at).getTime() > Date.now() ? "stop.waits" : "stop.ready" },
            { began: dateOf(running.started_at), opens: dateOf(running.opens_at) },
          )}
          help={say("wayBack.help")}
        >
          <PillButton
            variant="primary"
            label={intl.formatMessage({ id: busy ? "wayBack.stopping" : "stop.press" })}
            onPress={() => void stop()}
            disabled={busy}
          />
          {isMine !== null && (
            <PillButton
              label={intl.formatMessage({ id: "wayBack.mine" })}
              onPress={isMine}
              disabled={busy}
            />
          )}
        </NoticePanel>
      )}
      {failed !== null && failed !== "not_reachable" && !busy && <ProblemNotice problem={failed} />}
    </View>
  );
}
