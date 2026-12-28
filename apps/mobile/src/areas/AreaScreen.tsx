import { Text } from "@whitespace/ui";
import { useCallback } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { useLeave } from "../people/useLeave";
import { Opening } from "../places/Opening";
import type { AccountApi } from "../session/controller";
import { AboutScreen } from "../topics/AboutScreen";
import { atlasOf, readAreas } from "./areas";

/** Everybody's posts about one place or one inside it, the newest first. */
export function AreaScreen({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const leave = useLeave("/places");
  return (
    <Opening
      testID="area"
      back={leave}
      loading="area.loading"
      read={useCallback(() => readAreas(api), [api])}
    >
      {({ areas }) => {
        const atlas = atlasOf(areas, intl);
        const area = atlas.find(id);
        if (area === undefined) {
          return (
            <ActionScreen testID="area" back={leave}>
              <Text>{intl.formatMessage({ id: "area.gone" })}</Text>
            </ActionScreen>
          );
        }
        const name = atlas.full(area);
        return (
          <AboutScreen
            api={api}
            testID="area"
            name={name}
            label={intl.formatMessage({ id: "area.is" }, { place: name })}
            rule={intl.formatMessage({ id: "area.rule" })}
            empty={intl.formatMessage({ id: "area.empty" })}
            read={(cursor) => api.readArea(id, cursor)}
            leave={leave}
          />
        );
      }}
    </Opening>
  );
}
