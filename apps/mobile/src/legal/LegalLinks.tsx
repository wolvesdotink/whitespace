import { PillButton, useTheme } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useLinkTo } from "../navigation/useLinkTo";
import { OPEN_REPORT_PATH } from "../report/openReport";
import { FREE_SOFTWARE_PATH, LEGAL_DOCUMENTS, legalHref } from "./routes";

/** The way to each of the operator's legal texts, to a report without an account, and to the licences. */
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
      <OpenReportLink />
      <PillButton
        label={intl.formatMessage({ id: "freeSoftware.title" })}
        {...linkTo(FREE_SOFTWARE_PATH)}
      />
    </View>
  );
}

/** The way to the page that takes a report without an account. */
export function OpenReportLink() {
  const label = useIntl().formatMessage({ id: "openReport.title" });
  return <PillButton label={label} {...useLinkTo()(OPEN_REPORT_PATH)} />;
}
