import { Panel, PillButton, Text } from "@whitespace/ui";
import { Redirect } from "expo-router";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { useLinkTo } from "../navigation/useLinkTo";
import { Onboarding } from "../onboarding/OnboardingScreens";
import { needsOnboarding, useSession } from "../session/SessionProvider";

/**
 * Where an invitation link leads: `/invitation#<code>`. No browser sends what
 * stands after the `#`, so the code reaches no server's log. The start shows
 * here and not at `/welcome`, which is closed while the session loads: a
 * reload there would lose the code.
 */
export default function InvitationScreen() {
  const intl = useIntl();
  const home = useLinkTo()("/", "replace");
  const { state, actions } = useSession();
  if (state.status === "loading") return null;
  if (state.status === "none") return <Onboarding state={state} actions={actions} />;
  if (state.status !== "signed_in" || needsOnboarding(state)) return <Redirect href="/welcome" />;
  return (
    <ActionScreen
      actions={<PillButton label={intl.formatMessage({ id: "notFound.home" })} {...home} />}
    >
      <Panel gap="lg">
        <Text variant="headline" role="heading">
          {intl.formatMessage({ id: "invitation.title" })}
        </Text>
        <Text>{intl.formatMessage({ id: "invitation.body" })}</Text>
      </Panel>
    </ActionScreen>
  );
}
