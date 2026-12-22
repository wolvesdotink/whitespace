import { PillButton, useTheme } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useLinkTo } from "../navigation/useLinkTo";
import { LEGAL_DOCUMENTS, legalHref } from "./routes";

/** The way to each of the operator's legal texts. */
export function LegalLinks() {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  return (
    <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
      {LEGAL_DOCUMENTS.map(([document, title]) => (
        <PillButton
          key={document}
          label={intl.formatMessage({ id: title })}
          {...linkTo(legalHref(document))}
        />
      ))}
    </View>
  );
}
