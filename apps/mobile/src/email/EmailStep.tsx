import { Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { LockNote } from "../passkeys/LockNote";
import type { AccountApi } from "../session/controller";
import type { EmailState } from "./email";
import { NewAddress } from "./NewAddress";
import { WAY_BACK_OFFERED } from "./offered";

/**
 * What the step has to ask, or `null` where it asks nothing: the hub keeps no
 * addresses or did not answer, the account has one, or the device is too new.
 * What does not fit the key of the account is for the account page to say.
 */
async function questionOf(api: AccountApi): Promise<EmailState | null> {
  const read = await api.email.read();
  if (!read.ok || read.value?.address !== null || !read.value.fits) return null;
  const devices = await api.readDevices();
  const own = devices.ok ? devices.value.devices.find((device) => device.own) : undefined;
  return own?.newUntil === null ? read.value : null;
}

/** The last step after a sign-up: an address for the account, which the person can leave out. */
export function EmailStep({
  api,
  holdsKey,
  onDone,
}: {
  api: AccountApi;
  holdsKey: boolean;
  onDone: () => void;
}) {
  const intl = useIntl();
  const [state, setState] = useState<EmailState | null>(null);
  const done = useRef(onDone);
  done.current = onDone;
  useEffect(() => {
    let live = true;
    const settle = (next: EmailState | null) => {
      if (!live) return;
      if (next === null) done.current();
      else setState(next);
    };
    questionOf(api).then(settle, () => settle(null));
    return () => {
      live = false;
    };
  }, [api]);
  return (
    <ActionScreen
      testID="email-step"
      actions={
        // Also while it reads: a hub that never answers keeps nobody from the app.
        <PillButton label={intl.formatMessage({ id: "recovery.later" })} onPress={onDone} />
      }
    >
      <Panel gap="lg">
        <Text variant="title" role="heading">
          {intl.formatMessage({ id: state === null ? "account.title" : "email.stepTitle" })}
        </Text>
        {state === null ? (
          <Text tone="muted" aria-live="polite">
            {intl.formatMessage({ id: "email.loading" })}
          </Text>
        ) : (
          <>
            <Text>{intl.formatMessage({ id: "email.what" })}</Text>
            <Text>
              {intl.formatMessage({ id: WAY_BACK_OFFERED ? "email.wayBack" : "email.noWayBack" })}
            </Text>
            <Text>{intl.formatMessage({ id: "email.stepLater" })}</Text>
            {holdsKey && <LockNote lock={api.screenLock} />}
            <NewAddress {...{ api, holdsKey, state }} onDone={() => onDone()} />
          </>
        )}
      </Panel>
    </ActionScreen>
  );
}
