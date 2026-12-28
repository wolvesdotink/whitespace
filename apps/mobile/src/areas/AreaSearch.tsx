import { PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { type ReactNode, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import type { useLinkTo } from "../navigation/useLinkTo";
import type { Area, Atlas } from "./areas";

/** How many places a search shows at most. More letters find the others. */
const SHOWN_MOST = 50;

type Press = ReturnType<ReturnType<typeof useLinkTo>> | { readonly onPress: () => void };

/** Places as buttons or links, by what `press` makes of each. */
export function AreaPills({
  areas,
  label,
  press,
  testID,
}: {
  areas: readonly Area[];
  label: (area: Area) => string;
  press: (area: Area) => Press;
  testID?: string;
}) {
  const theme = useTheme();
  return (
    <View
      {...(testID !== undefined && { testID })}
      style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}
    >
      {areas.map((area) => (
        <PillButton key={area.id} label={label(area)} {...press(area)} />
      ))}
    </View>
  );
}

/**
 * A field that finds places by their name, inside `country` if it is given.
 * It searches on the device and sends nothing. While it is empty, `children`
 * stand under it.
 */
export function AreaSearch({
  atlas,
  country = null,
  press,
  children,
}: {
  atlas: Atlas;
  country?: Area | null;
  press: (area: Area) => Press;
  children?: ReactNode;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [words, setWords] = useState("");
  const searching = words.trim() !== "";
  const found = searching ? atlas.search(words, country) : [];
  return (
    <View style={{ gap: theme.space.lg }}>
      <TextField
        testID="area-search"
        label={intl.formatMessage({ id: "area.search" })}
        hint={intl.formatMessage({ id: "area.searchHint" })}
        value={words}
        onChangeText={setWords}
        autoCorrect={false}
      />
      <Text aria-live="polite" tone="muted">
        {searching
          ? intl.formatMessage(
              { id: "area.found" },
              { found: found.length, most: SHOWN_MOST, more: `${found.length > SHOWN_MOST}` },
            )
          : ""}
      </Text>
      {searching ? (
        <AreaPills
          testID="areas-found"
          areas={found.slice(0, SHOWN_MOST)}
          label={country === null ? atlas.full : atlas.name}
          press={press}
        />
      ) : (
        children
      )}
    </View>
  );
}
