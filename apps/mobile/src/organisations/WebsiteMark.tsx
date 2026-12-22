import { Panel, PillButton, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { Linking } from "react-native";
import { isolate } from "../i18n/isolate";
import type { LegalNotice, PublicPage } from "./api";

/**
 * The mark of a verified organisation: which website it showed it controls,
 * when, and that nothing else was checked. The address stands in the button
 * that opens it, whole and in ASCII. Nothing is fetched from it before.
 */
export function WebsiteMark({ website, verifiedAt }: Pick<PublicPage, "website" | "verifiedAt">) {
  const intl = useIntl();
  const date = intl.formatDate(new Date(verifiedAt * 1000), { dateStyle: "long" });
  return (
    <Panel gap="lg" testID="website-mark">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "organisationPage.verified" })}
      </Text>
      <Text>{intl.formatMessage({ id: "organisationPage.verifiedMeans" }, { date })}</Text>
      <PillButton
        role="link"
        href={website}
        onPress={() => void Linking.openURL(website).catch(() => undefined)}
        label={intl.formatMessage(
          { id: "organisationPage.openWebsite" },
          { website: isolate(website) },
        )}
      />
    </Panel>
  );
}

/** The legal notice as its organisation wrote it. Each text is a paragraph of its own. */
export function NoticeText({ notice }: { notice: LegalNotice }) {
  return (
    <>
      <Text>{notice.entity}</Text>
      <Text>{notice.address}</Text>
      <Text>{notice.contact}</Text>
    </>
  );
}
