import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { type ReactNode, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { PageLinks } from "./links";
import { PersonTitle } from "./PersonTitle";

export type PageHeaderProps = {
  /** The page's name, such as a person's display name. Shown as it is stored. */
  name: string;
  /** What identifies the page, such as `@handle`, already formatted. */
  identifier?: string;
  /** On the page of a person, what they say they are. */
  title?: string | null | undefined;
  /** The page's description, such as a bio. Line breaks show as they are. */
  description?: string;
  /** The links of the page, as the hub sends them. */
  links?: readonly string[] | undefined;
  /** The legal notice of a person, which shows after a press. */
  notice?: string | null | undefined;
  /**
   * Content only the page's owner sees, such as their own numbers. The
   * caller decides whether the viewer is the owner; the header does not
   * know.
   */
  ownerOnly?: ReactNode;
  /** Controls for the page, such as editing it. */
  actions?: ReactNode;
  testID?: string;
};

/**
 * The top of a page: its name, what identifies it, a person's title, its
 * description, its links, a person's legal notice, and room for actions. It
 * takes its content as props and knows nothing of accounts, so the same header serves a person, an organisation or a
 * project. There is no picture yet: the hub has no avatars.
 *
 * Each value is its own paragraph, so a right-to-left name or bio keeps its
 * direction and does not reorder the text around it.
 */
export function PageHeader({
  name,
  identifier,
  title,
  description,
  links = [],
  notice,
  ownerOnly,
  actions,
  testID,
}: PageHeaderProps) {
  const theme = useTheme();
  return (
    <Panel {...(testID !== undefined && { testID })} gap="lg">
      <View style={{ gap: theme.space.xs }}>
        <Text variant="title" role="heading">
          {name}
        </Text>
        {identifier !== undefined && <Text tone="muted">{identifier}</Text>}
        <PersonTitle title={title} />
      </View>
      {description !== undefined && description.trim() !== "" && <Text>{description}</Text>}
      <PageLinks links={links} />
      {notice != null && <Notice text={notice} />}
      {ownerOnly}
      {actions !== undefined && (
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
          {actions}
        </View>
      )}
    </Panel>
  );
}

function Notice({ text }: { text: string }) {
  const intl = useIntl();
  const theme = useTheme();
  const [open, setOpen] = useState(false);
  return (
    <View style={{ gap: theme.space.sm, alignItems: "flex-start" }}>
      <PillButton
        label={intl.formatMessage({ id: "organisation.notice" })}
        expanded={open}
        onPress={() => setOpen(!open)}
      />
      {open && <Text>{text}</Text>}
    </View>
  );
}
