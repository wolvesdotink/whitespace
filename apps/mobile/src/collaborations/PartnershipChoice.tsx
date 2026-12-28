import { Text } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import type { FocusTarget } from "../components/focus";
import { isolate } from "../i18n/isolate";
import { PagePick } from "../places/PagePick";
import type { AccountApi } from "../session/controller";
import { PagedList } from "../state/pagedList";
import { COLLABORATIONS_OFFERED } from "./offered";
import { type OwnPartnership, readOwnPartnerships } from "./partners";

/**
 * The partnership that the post or the story being written counts for, among
 * those with a paid month that runs. Shows nothing for a person without one.
 */
export function PartnershipChoice({
  api,
  partnership,
  editable,
  onChoose,
  blockRef,
}: {
  api: AccountApi;
  partnership: OwnPartnership | null;
  editable: boolean;
  onChoose: (partnership: OwnPartnership | null) => void;
  blockRef?: (view: FocusTarget | null) => void;
}) {
  const intl = useIntl();
  const focused = useIsFocused();
  const [list] = useState(() => new PagedList<OwnPartnership>(() => readOwnPartnerships(api)));
  // One can begin or end while the app runs.
  useEffect(() => {
    if (COLLABORATIONS_OFFERED && focused) void list.refresh();
  }, [list, focused]);
  return (
    <PagePick
      list={list}
      offered={COLLABORATIONS_OFFERED}
      shows={() => true}
      words={{
        chosen: (name) => intl.formatMessage({ id: "collaborations.partnership.chosen" }, { name }),
        change: intl.formatMessage({ id: "collaborations.partnership.change" }),
        none: intl.formatMessage({ id: "collaborations.partnership.none" }),
        unnamed: intl.formatMessage({ id: "places.unnamed" }),
        loading: intl.formatMessage({ id: "collaborations.parts.loading" }),
      }}
      page={partnership}
      unread={null}
      needed={false}
      read={async (id) => {
        const value = list.getSnapshot().items.find((one) => one.id === id);
        return value === undefined
          ? { ok: false, problem: { kind: "collaboration", code: "partnership_not_running" } }
          : { ok: true, value };
      }}
      editable={editable}
      onOpen={() => {}}
      onChoose={onChoose}
      testID="choose-partnership"
      {...(blockRef && { blockRef })}
    >
      {partnership !== null && (
        <Text testID="meaning-partnership" variant="caption" tone="muted" aria-live="polite">
          {intl.formatMessage(
            { id: "collaborations.partnership.chosenMeans" },
            { name: isolate(partnership.name) },
          )}
        </Text>
      )}
    </PagePick>
  );
}
