import { IconButton, SurfaceProvider, Text, useTheme } from "@whitespace/ui";
import { type ReactNode, useState } from "react";
import { useIntl } from "react-intl";
import { useWindowDimensions, View } from "react-native";
import { PageAvatar } from "../page/PageAvatar";
import { BylineView, type TimelineByline } from "../page/Timeline";
import { nameOf, pictureOfByline } from "../people/PeopleList";
import type { Byline } from "../state/accountStores";

/** How many pictures stand for a group. */
const PICTURED = 3;

/** The least width, in text of the usual size, that has room for pictures beside the names. */
const WITH_PICTURES = 300;

/**
 * Whom a conversation is with, beside the arrow that leaves it, and what else
 * the person can do about it, one press away. It stays while the messages
 * scroll.
 */
export function ThreadBar({
  children,
  more,
}: {
  children: ReactNode;
  /** Its state, from `useMore`, and the buttons it opens. Left out where there are none. */
  more?: { readonly state: ReturnType<typeof useMore>; readonly actions: ReactNode } | undefined;
}) {
  const intl = useIntl();
  const theme = useTheme();
  return (
    <View style={{ gap: theme.space.sm }}>
      <View
        style={{
          flexDirection: "row",
          alignItems: "center",
          gap: theme.space.sm,
          minHeight: theme.touch.control,
        }}
      >
        <View style={{ flex: 1, minWidth: 0 }}>{children}</View>
        {more !== undefined && (
          <IconButton
            icon="more"
            variant="soft"
            label={intl.formatMessage({ id: "messages.more" })}
            expanded={more.state.open}
            onPress={more.state.toggle}
          />
        )}
      </View>
      {more?.state.open === true && (
        <View
          testID="conversation-more"
          style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}
        >
          {more.actions}
        </View>
      )}
    </View>
  );
}

/** Whether the buttons of a `ThreadBar` show. The screen holds it, since the bar can move into the page. */
export function useMore() {
  const [open, setOpen] = useState(false);
  return { open, toggle: () => setOpen(!open) };
}

/** The other person of a conversation. */
export function PersonOfThread({ byline }: { byline: TimelineByline }) {
  const { width, fontScale } = useWindowDimensions();
  const pictured = width / fontScale >= WITH_PICTURES;
  return <BylineView byline={byline} whole={!pictured} pictured={pictured} />;
}

/** A group: the pictures of some people in it, one over the other, and its title. */
export function GroupOfThread({ title, people }: { title: string; people: readonly Byline[] }) {
  const theme = useTheme();
  const { width, fontScale } = useWindowDimensions();
  return (
    <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.sm }}>
      {width / fontScale >= WITH_PICTURES && <PeopleStack people={people} />}
      <View style={{ flexShrink: 1, minWidth: 0 }}>
        <Text variant="label" numberOfLines={2} aria-hidden>
          {title}
        </Text>
      </View>
    </View>
  );
}

/** Up to three pictures of `people`, each over the edge of the one before. The names stand beside it. */
export function PeopleStack({ people }: { people: readonly Byline[] }) {
  const intl = useIntl();
  const theme = useTheme();
  const { tiny } = theme.avatarSize;
  const edge = 2;
  return (
    <View aria-hidden style={{ flexDirection: "row" }}>
      {people.slice(0, PICTURED).map((byline, index) => (
        <View
          key={byline.kind === "profile" ? byline.profile.account : index}
          style={{
            marginStart: index === 0 ? 0 : -(tiny + 2 * edge) / 3,
            padding: edge,
            borderRadius: theme.radius.pill,
            backgroundColor: theme.colors.frame,
          }}
        >
          <SurfaceProvider surface="frame">
            <PageAvatar size="tiny" name={nameOf(byline, intl)} {...pictureOfByline(byline)} />
          </SurfaceProvider>
        </View>
      ))}
    </View>
  );
}
