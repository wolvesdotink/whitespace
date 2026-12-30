import type { MessageId } from "@whitespace/i18n";
import { type IconName, LinkRow, PillButton, useTheme } from "@whitespace/ui";
import type { Href } from "expo-router";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useLinkTo } from "../navigation/useLinkTo";
import { OPEN_REPORT_PATH } from "../report/openReport";
import { FREE_SOFTWARE_PATH, LEGAL_DOCUMENTS, legalHref, TRANSPARENCY_PATH } from "./routes";

/** The way to each of the operator's legal texts, to a report without an account, to what was reported and decided, and to the licences. */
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
        label={intl.formatMessage({ id: "transparency.title" })}
        {...linkTo(TRANSPARENCY_PATH)}
      />
      <PillButton
        label={intl.formatMessage({ id: "freeSoftware.title" })}
        {...linkTo(FREE_SOFTWARE_PATH)}
      />
    </View>
  );
}

/** The same as rows, for the account's settings. */
export function LegalRows() {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const row = (icon: IconName, id: MessageId, href: Href) => (
    <LinkRow key={id} icon={icon} title={intl.formatMessage({ id })} {...linkTo(href)} />
  );
  return (
    <>
      {LEGAL_DOCUMENTS.map(([document, title]) => row("text", title, legalHref(document)))}
      {row("flag", "openReport.title", OPEN_REPORT_PATH)}
      {row("chart", "transparency.title", TRANSPARENCY_PATH)}
      {row("info", "freeSoftware.title", FREE_SOFTWARE_PATH)}
    </>
  );
}

/** The way to the page that takes a report without an account. */
export function OpenReportLink() {
  const label = useIntl().formatMessage({ id: "openReport.title" });
  return <PillButton label={label} {...useLinkTo()(OPEN_REPORT_PATH)} />;
}
