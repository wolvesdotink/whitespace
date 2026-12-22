import { Text, TextLink } from "@whitespace/ui";
import type { ReactNode } from "react";
import { useIntl } from "react-intl";
import { useLinkTo } from "../navigation/useLinkTo";

/** What an account is for, once on a page, with the ways to one. */
export function VisitorLine() {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const link = (href: "/welcome" | "/sign-in-with-phrase") => (words: ReactNode[]) => (
    <TextLink key={href} {...linkTo(href)}>
      {words.join("")}
    </TextLink>
  );
  return (
    <Text testID="visitor-line">
      {intl.formatMessage(
        { id: "visitor.line" },
        { create: link("/welcome"), signIn: link("/sign-in-with-phrase") },
      )}
    </Text>
  );
}
