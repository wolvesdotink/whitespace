import type { MessageId } from "@whitespace/i18n";
import { EmptyState, type IconName, Panel, Screen } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { useTabBarScroll } from "../navigation/useTabBarScroll";
import { useTabBarSpace } from "../navigation/useTabBarSpace";

export type NotBuiltScreenProps = {
  icon: IconName;
  titleId: MessageId;
  bodyId: MessageId;
  /** A way on, such as trying again, where there is one. */
  action?: { labelId: MessageId; onPress: () => void };
  /** Names the screen for tests; its scroll view gets `${testID}-scroll`. */
  testID?: string;
};

/**
 * A tab whose feature does not exist yet. It says so plainly and what the
 * feature will do, instead of showing a mock-up.
 */
export function NotBuiltScreen({
  icon,
  titleId,
  bodyId,
  action,
  testID = "not-built",
}: NotBuiltScreenProps) {
  const intl = useIntl();
  const tabBar = useTabBarSpace();
  const scroll = useTabBarScroll();
  return (
    // The tab bar floats over the bottom edge and covers its safe area. The
    // screen is short, so its scrolling leaves the bar full, but a long
    // translation or a large text size can make it long enough to shrink it.
    <Screen edges={["top", "left", "right"]} endSpace={tabBar} scroll={scroll} testID={testID}>
      <Panel>
        <EmptyState
          icon={icon}
          title={intl.formatMessage({ id: titleId })}
          body={intl.formatMessage({ id: bodyId })}
          {...(action !== undefined && {
            action: { label: intl.formatMessage({ id: action.labelId }), onPress: action.onPress },
          })}
        />
      </Panel>
    </Screen>
  );
}
