import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { type ReactNode, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import type { PagePicture } from "../state/pictures";
import { PageLinks } from "./links";
import { PageAvatar } from "./PageAvatar";
import { PersonTitle } from "./PersonTitle";

export type PageHeaderProps = {
  /** The page's name, such as a person's display name. Shown as it is stored. */
  name: string;
  /** On a page itself, its picture, or none for its initials. Left out where the header names a page shown elsewhere. */
  avatar?: { readonly picture?: PagePicture };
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
  /** Round buttons beside the picture, such as sharing the page. */
  corner?: ReactNode;
  /** Controls for the page, such as editing it. */
  actions?: ReactNode;
  testID?: string;
};

/**
 * The top of a page: its picture, its name, what identifies it, a person's title, its
 * description, its links, a person's legal notice, and room for actions. It
 * takes its content as props and knows nothing of accounts, so the same header serves a person, an organisation or a
 * project.
 *
 * Each value is its own paragraph, so a right-to-left name or bio keeps its
 * direction and does not reorder the text around it.
 */
export function PageHeader({
  name,
  avatar,
  identifier,
  title,
  description,
  links = [],
  notice,
  ownerOnly,
  corner,
  actions,
  testID,
}: PageHeaderProps) {
  const theme = useTheme();
  return (
    <Panel {...(testID !== undefined && { testID })} gap="lg">
      {(avatar !== undefined || corner !== undefined) && (
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
          {avatar !== undefined && <PageAvatar name={name} {...avatar} size="page" />}
          {corner !== undefined && <Corner>{corner}</Corner>}
        </View>
      )}
      <View style={{ gap: theme.space.xs }}>
        <Text variant="headline" role="heading">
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

/**
 * Round buttons at the end of the picture's row, three in a line, or under it
 * where they have no room beside it.
 */
export function Corner({ children, testID }: { children: ReactNode; testID?: string }) {
  const theme = useTheme();
  return (
    <View
      testID={testID}
      style={{
        flexGrow: 1,
        flexShrink: 1,
        flexBasis: 3 * theme.touch.control + 2 * theme.space.sm,
        flexDirection: "row",
        flexWrap: "wrap",
        justifyContent: "flex-end",
        alignItems: "flex-start",
        gap: theme.space.sm,
      }}
    >
      {children}
    </View>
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
