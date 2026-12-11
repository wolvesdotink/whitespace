import type { MessageId } from "@whitespace/i18n";
import { EmptyState, type IconName, Panel, Screen } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { useTabBarSpace } from "../navigation/useTabBarSpace";

export type NotBuiltScreenProps = {
  icon: IconName;
  titleId: MessageId;
  bodyId: MessageId;
};

/**
 * A tab whose feature does not exist yet. It says so plainly and what the
 * feature will do, instead of showing a mock-up.
 */
export function NotBuiltScreen({ icon, titleId, bodyId }: NotBuiltScreenProps) {
  const intl = useIntl();
  const tabBar = useTabBarSpace();
  return (
    // The tab bar floats over the bottom edge and covers its safe area.
    <Screen edges={["top", "left", "right"]} endSpace={tabBar}>
      <Panel padding="sm">
        <EmptyState
          icon={icon}
          title={intl.formatMessage({ id: titleId })}
          body={intl.formatMessage({ id: bodyId })}
        />
      </Panel>
    </Screen>
  );
}
