import type { MessageId } from "@whitespace/i18n";
import { PillButton, useTheme } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";

/** The orders a person can choose for a list, each with its button's label. */
export function OrderButtons<O extends string>({
  orders,
  chosen,
  onChoose,
}: {
  orders: readonly (readonly [O, MessageId])[];
  chosen: O;
  /** Called with another order than the chosen one. */
  onChoose: (order: O) => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  return (
    <View
      style={{
        flexDirection: "row",
        gap: theme.space.sm,
        flexWrap: "wrap",
        alignItems: "center",
      }}
    >
      {orders.map(([order, label]) => (
        <PillButton
          key={order}
          variant={chosen === order ? "primary" : "outline"}
          active={chosen === order}
          label={intl.formatMessage({ id: label })}
          onPress={() => {
            if (order !== chosen) onChoose(order);
          }}
        />
      ))}
    </View>
  );
}
