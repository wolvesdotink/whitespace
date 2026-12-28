import { Panel } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { inWords } from "../collections/words";
import { ChangeNotice } from "../members/useChange";
import type { AccountApi } from "../session/controller";
import { useAbout } from "../topics/useAbout";
import { AreaChoice } from "./AreaChoice";
import type { Area } from "./areas";

/** The choice of the place a post is about, for whom `PostTopic` offers its topic, and as it does. */
export function PostArea({
  api,
  post,
  area,
  organisation,
  named = false,
  onChanged,
  onFailed,
}: {
  api: AccountApi;
  post: string;
  area: Area | null;
  organisation?: string | undefined;
  named?: boolean;
  onChanged: (area: Area | null) => void;
  onFailed: () => void;
}) {
  const intl = useIntl();
  const { change, choose, buttonRef } = useAbout<Area | null>({
    api,
    send: (next) => api.setArea(post, next?.id ?? null, organisation),
    changed: "area.changed",
    onChanged,
    onFailed,
  });
  return (
    <Panel testID="post-area">
      <AreaChoice
        api={api}
        chosen={
          area !== null && named
            ? intl.formatMessage({ id: "area.is" }, { place: inWords(area.name, intl.locale) })
            : intl.formatMessage({ id: area === null ? "area.unset" : "area.yours" })
        }
        editable={!change.busy}
        onChoose={(next) => {
          // A lost answer can have set one that this screen does not know.
          if (next === null || next.id !== area?.id) choose(next);
        }}
        buttonRef={buttonRef}
      />
      <ChangeNotice change={change} />
    </Panel>
  );
}
