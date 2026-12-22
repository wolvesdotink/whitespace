import { PillButton, Text, TextLink } from "@whitespace/ui";
import type { Href } from "expo-router";
import type { ReactNode } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useLinkTo } from "../navigation/useLinkTo";
import { openReportHref } from "../report/openReport";

/** What an account is for, once on a page, with the ways to one, and the report of `page`. */
export function VisitorLine({ page }: { page?: Href }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const link = (href: "/welcome" | "/sign-in-with-phrase") => (words: ReactNode[]) => (
    <TextLink key={href} {...linkTo(href)}>
      {words.join("")}
    </TextLink>
  );
  return (
    <>
      <Text testID="visitor-line">
        {intl.formatMessage(
          { id: "visitor.line" },
          { create: link("/welcome"), signIn: link("/sign-in-with-phrase") },
        )}
      </Text>
      {page !== undefined && (
        <View style={{ alignItems: "flex-start" }}>
          <PillButton
            label={intl.formatMessage({ id: "visitor.report" })}
            {...linkTo(openReportHref(page))}
          />
        </View>
      )}
    </>
  );
}
