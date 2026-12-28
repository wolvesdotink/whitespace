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

/**
 * Signs in with a passkey. The button that leads here opened the system's
 * sheet already, so the page shows behind it, and says after it why nobody is
 * signed in and what else there is.
 */
export function SignInPasskey({
  busy,
  problem,
  onUse,
  onBack,
}: {
  busy: boolean;
  problem: Problem | null;
  onUse: () => void;
  onBack: () => void;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const say = (id: MessageId) => intl.formatMessage({ id });
  // It is off while the sheet is open, and a browser then drops the focus.
  const use = useRef<FocusTarget>(null);
  useEffect(() => {
    if (!busy) refocus(use.current);
  }, [busy]);
  return (
    <ActionScreen
      testID="sign-in-passkey"
      back={onBack}
      backDisabled={busy}
      actions={
        <>
          <PillButton
            label={say("passkey.signIn.words")}
            {...linkTo("/sign-in-with-phrase")}
            disabled={busy}
          />
          <PillButton
            ref={use}
            variant="primary"
            label={say(busy ? "signIn.busy" : "passkey.signIn.use")}
            onPress={onUse}
            disabled={busy}
          />
        </>
      }
    >
      <Panel gap="lg">
        <Icon name="key" decorative />
        <Text variant="title" level={1}>
          {say("signIn.title")}
        </Text>
        {/* First, since the rest can be longer than the screen. */}
        {problem !== null && !busy && <ProblemNotice problem={problem} />}
        <Text>{say("passkey.signIn.body")}</Text>
        {Platform.OS === "web" && <Text>{say("passkey.signIn.phone")}</Text>}
      </Panel>
    </ActionScreen>
  );
}
