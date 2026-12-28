import { Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { isolate } from "../i18n/isolate";
import { VOICES_OFFERED } from "../members/offered";
import { useLinkTo } from "../navigation/useLinkTo";
import { organisationPageHref } from "../organisations/routes";
import type { AccountApi } from "../session/controller";
import { pageRefusal } from "../session/problems";
import { inBatches, LOOKUPS_AT_ONCE } from "../state/accountStores";

/**
 * The organisations about whose new main key the person has not answered, for
 * a place where something of theirs may be missing, such as above the feed.
 * Their pages ask, so one whose page is gone is left out. With `only` it says
 * so of that one alone. `after` makes it look again, unless it is `null`.
 */
export function OpenMainKeys({
  api,
  after,
  only,
  means = "mainKey.open",
}: {
  api: AccountApi;
  after: unknown;
  only?: string;
  means?: "mainKey.open" | "mainKey.openDraft";
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  /** Without a name if its page did not answer. */
  const [asked, setAsked] = useState<readonly { id: string; name: string | null }[]>([]);
  useEffect(() => {
    if (!VOICES_OFFERED || after === null) return;
    let gone = false;
    const look = async () => {
      const open = await api.voice.readOpenQuestions();
      if (!open.ok || gone) return;
      const ids = open.value.filter((id) => only === undefined || id === only);
      const names = new Map<string, string | null>();
      await inBatches(ids, LOOKUPS_AT_ONCE, async (id) => {
        const page = await api.organisations.readFound(id);
        if (page.ok) names.set(id, page.value.name);
        else if (pageRefusal(page.problem) !== "not_found") names.set(id, null);
      });
      if (gone) return;
      setAsked(
        ids.flatMap((id) => {
          const name = names.get(id);
          return name === undefined ? [] : [{ id, name }];
        }),
      );
    };
    void look();
    return () => {
      gone = true;
    };
  }, [api, after, only]);
  return asked.map(({ id, name }) => (
    <Panel key={id} gap="md" testID="main-key-open">
      <Text>
        {name === null
          ? intl.formatMessage({ id: "mainKey.openUnnamed" })
          : intl.formatMessage({ id: means }, { from: isolate(name) })}
      </Text>
      <PillButton
        label={intl.formatMessage({ id: "mainKey.openPage" })}
        {...linkTo(organisationPageHref(id))}
      />
    </Panel>
  ));
}
