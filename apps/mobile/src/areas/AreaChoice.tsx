import { PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useEffect, useMemo, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { Fold } from "../components/Choice";
import type { FocusTarget } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import type { AccountApi, Outcome } from "../session/controller";
import { AreaSearch } from "./AreaSearch";
import { type Area, type Areas, atlasOf, readAreas } from "./areas";

/**
 * The choice of the place a post is about, or of none. It offers no place by
 * itself, neither the last one nor one near: only a search. The app reads the
 * list once the choice opens.
 */
export function AreaChoice({
  api,
  chosen,
  editable,
  onChoose,
  buttonRef,
  blockRef,
}: {
  api: AccountApi;
  /** The sentence of what is chosen. */
  chosen: string;
  editable: boolean;
  onChoose: (area: Area | null) => void;
  buttonRef?: (view: FocusTarget | null) => void;
  blockRef?: (view: FocusTarget | null) => void;
}) {
  const intl = useIntl();
  return (
    <Fold
      chosen={chosen}
      change={intl.formatMessage({ id: "area.change" })}
      editable={editable}
      open={(close) => (
        <Finding
          api={api}
          choose={(area) => {
            onChoose(area);
            close();
          }}
        />
      )}
      buttonRef={buttonRef}
      blockRef={blockRef}
    >
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "area.why" })}
      </Text>
    </Fold>
  );
}

function Finding({ api, choose }: { api: AccountApi; choose: (area: Area | null) => void }) {
  const intl = useIntl();
  const theme = useTheme();
  const [list, setList] = useState<Outcome<Areas> | null>(null);
  const load = useCallback(async () => {
    setList(null);
    setList(await readAreas(api));
  }, [api]);
  useEffect(() => void load(), [load]);
  const atlas = useMemo(() => (list?.ok ? atlasOf(list.value.areas, intl) : null), [list, intl]);
  return (
    <View testID="area-choice" style={{ gap: theme.space.md }}>
      <Text variant="label">{intl.formatMessage({ id: "area.question" })}</Text>
      {list === null && (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "area.loading" })}
        </Text>
      )}
      {list?.ok === false && (
        <ProblemNotice
          problem={list.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void load(),
          }}
        />
      )}
      {atlas !== null && (
        <AreaSearch atlas={atlas} press={(area) => ({ onPress: () => choose(area) })} />
      )}
      <View style={{ alignItems: "flex-start" }}>
        <PillButton label={intl.formatMessage({ id: "area.none" })} onPress={() => choose(null)} />
      </View>
    </View>
  );
}
