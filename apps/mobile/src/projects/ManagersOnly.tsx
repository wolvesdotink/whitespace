import { Panel, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { isolate } from "../i18n/isolate";

/** What a member of the organisation called `name` reads where its owners and admins decide about its projects. */
export function ManagersOnly({
  testID,
  name,
  back,
}: {
  testID: string;
  name: string;
  back: () => void;
}) {
  const intl = useIntl();
  return (
    <ActionScreen testID={testID} back={back}>
      <Panel>
        <Text>
          {intl.formatMessage(
            { id: "projects.voice.managersOnly" },
            { organisation: isolate(name) },
          )}
        </Text>
      </Panel>
    </ActionScreen>
  );
}
