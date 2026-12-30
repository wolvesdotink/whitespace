import { Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import type { AccountApi } from "../session/controller";
import { type Byline, bylinesOf, storesFor, useSnapshot } from "../state/accountStores";
import { bylineOf } from "./PeopleList";
import { pageHref } from "./routes";
import { useLeave } from "./useLeave";

/**
 * The people from whose own computers this device loads photos, by an
 * answer kept on the device or by one of this session, each with the
 * button that takes it back. Photos already here stay until they leave
 * the image store.
 */
export function NodeList({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave("/account");
  const { nodes, announcer } = storesFor(api);
  const accounts = useSnapshot(nodes);
  const start = useRef<FocusTarget>(null);
  const [bylines, setBylines] = useState<ReadonlyMap<string, Byline>>();
  // The names are read once: the list only gets shorter while it is open.
  useEffect(() => {
    void bylinesOf(api, nodes.getSnapshot()).then(setBylines);
  }, [api, nodes]);
  return (
    <ActionScreen testID="own-computers" back={leave}>
      <View ref={start} tabIndex={-1}>
        <Text variant="headline" level={1}>
          {intl.formatMessage({ id: "node.title" })}
        </Text>
      </View>
      <Text>
        {intl.formatMessage({ id: accounts.length === 0 ? "node.empty" : "node.listBody" })}
      </Text>
      {bylines !== undefined &&
        accounts.map((account) => {
          const byline = bylineOf(bylines.get(account) ?? { kind: "unknown" }, intl, (handle) =>
            linkTo(pageHref(handle, account)),
          );
          const name = isolate(byline.name);
          return (
            <Panel key={account} gap="sm">
              <BylineView byline={byline} />
              <View style={{ flexDirection: "row" }}>
                <PillButton
                  label={intl.formatMessage({ id: NAMED_LABELS.askAboutNode.label })}
                  name={intl.formatMessage({ id: NAMED_LABELS.askAboutNode.name }, { name })}
                  onPress={() => {
                    nodes.forget(account);
                    // The focused button left with its row.
                    focus(start.current);
                    announcer.say("node.forgotten", { name });
                  }}
                />
              </View>
            </Panel>
          );
        })}
    </ActionScreen>
  );
}
