import type { Wish } from "@whitespace/crypto/feed";
import type { MessageId } from "@whitespace/i18n";
import { LinkRow, Panel, PillButton, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { Choices } from "../components/Choices";
import { useLinkTo } from "../navigation/useLinkTo";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { QUALITY_NAMES, WISHES } from "../state/quality";

const MEANS = {
  automatic: "quality.automaticMeans",
  sparing: "quality.sparingMeans",
  best: "quality.bestMeans",
} as const satisfies Record<Wish, MessageId>;

/** The account screen's way to `QualityScreen`. */
export function QualityRow({ disabled }: { disabled: boolean }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <LinkRow
      icon="photo"
      title={intl.formatMessage({ id: "quality.title" })}
      body={intl.formatMessage({ id: "quality.accountBody" })}
      {...linkTo("/picture-quality")}
      disabled={disabled}
    />
  );
}

/** Shows and changes how good photos and videos look on this device. */
export function QualityScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const leave = useLeave("/account");
  const { quality } = storesFor(api);
  const chosen = useSnapshot(quality);
  return (
    <ActionScreen testID="picture-quality" back={leave}>
      <Text variant="headline" level={1}>
        {say("quality.title")}
      </Text>
      <Panel gap="lg">
        <Choices question={say("quality.question")} testID="quality">
          {WISHES.map((wish) => (
            <PillButton
              key={wish}
              label={say(QUALITY_NAMES[wish])}
              variant={chosen === wish ? "primary" : "soft"}
              active={chosen === wish}
              onPress={() => quality.choose(wish)}
            />
          ))}
        </Choices>
        <Text aria-live="polite" testID="quality-means">
          {say(MEANS[chosen])}
        </Text>
        {chosen !== quality.inForce() && <Text>{say("quality.systemSaves")}</Text>}
      </Panel>
      <Panel gap="lg">
        <Text>{say("quality.stays")}</Text>
      </Panel>
    </ActionScreen>
  );
}
