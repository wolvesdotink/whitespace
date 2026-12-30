import type { MessageId } from "@whitespace/i18n";
import { Icon, Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useRef } from "react";
import { useIntl } from "react-intl";
import { Platform } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLinkTo } from "../navigation/useLinkTo";
import type { Problem } from "../session/problems";
import { WAY_BACK_PATH } from "../wayBack/api";

/**
 * The ways into an account: a passkey, another device, the 24 words or a key file. Where
 * this device can use passkeys, the button that leads here opened the system's
 * sheet already, so the page shows behind it, and says after it why nobody is
 * signed in and what else there is. The other ways stay open meanwhile.
 * They stand in the page and not in the bar of the actions, which Android
 * covers with its own bar when it knows no passkey.
 */
export function SignInPasskey({
  busy,
  isAsked,
  problem,
  asked,
  comesBack,
  onUse,
  onKeyFile,
  onBack,
}: {
  busy: boolean;
  /** Whether the system's sheet is open. Leaving the page closes it. */
  isAsked: boolean;
  problem: Problem | null;
  /** Whether this device asked for an account by mail and waits. */
  asked: boolean;
  /** Whether this hub can bring an account back by mail. */
  comesBack: boolean;
  /** Left out where this device cannot use a passkey. */
  onUse?: () => void;
  /** Lets the person choose a key file. Left out where this device can choose none. */
  onKeyFile?: () => void;
  onBack: () => void;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const isOff = busy && !isAsked;
  // It is off while the sheet is open, and a browser then drops the focus.
  const use = useRef<FocusTarget>(null);
  useEffect(() => {
    if (!busy) refocus(use.current);
  }, [busy]);
  return (
    <ActionScreen
      testID="sign-in-passkey"
      back={onBack}
      backDisabled={isOff}
      {...(onUse && {
        actions: (
          <PillButton
            ref={use}
            variant="primary"
            label={say(isAsked ? "passkey.busy" : busy ? "signIn.busy" : "passkey.signIn.use")}
            onPress={onUse}
            disabled={busy}
          />
        ),
      })}
    >
      <Panel gap="lg">
        <Icon name="key" decorative />
        <Text variant="headline" level={1}>
          {say("signIn.title")}
        </Text>
        {/* First, since the rest can be longer than the screen. */}
        {problem !== null && !busy && <ProblemNotice problem={problem} />}
        <Text>{say(onUse ? "passkey.signIn.body" : "signIn.choose")}</Text>
        <PillButton
          label={say("approval.use")}
          {...linkTo("/sign-in-with-device")}
          disabled={isOff}
        />
        <PillButton
          label={say("passkey.signIn.words")}
          {...linkTo("/sign-in-with-phrase")}
          disabled={isOff}
        />
        {onKeyFile && (
          <PillButton
            label={say(isOff ? "signIn.busy" : "keyFile.signIn")}
            onPress={onKeyFile}
            disabled={isOff}
          />
        )}
        {onUse && Platform.OS === "web" && <Text>{say("passkey.signIn.phone")}</Text>}
        {comesBack && (
          <PillButton
            label={say(asked ? "wayBack.show" : "wayBack.cannot")}
            {...linkTo(WAY_BACK_PATH)}
            disabled={isOff}
          />
        )}
      </Panel>
    </ActionScreen>
  );
}
