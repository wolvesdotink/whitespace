import { Panel, PillButton, Rail, Text, useTheme } from "@whitespace/ui";
import { useCallback, useState } from "react";
import { useIntl } from "react-intl";
import { useWindowDimensions, View } from "react-native";
import { useLinkTo } from "../navigation/useLinkTo";
import type { AccountApi, Collection } from "../session/controller";
import { collectionHref } from "./routes";
import { inWords } from "./words";

/**
 * The running collections, and how to read them again. A read that fails
 * leaves what shows: the sample under them says why the hub does not answer.
 */
export function useCollections(api: AccountApi) {
  const [collections, setCollections] = useState<readonly Collection[]>([]);
  const read = useCallback(async () => {
    const answer = await api.readCollections();
    if (answer.ok) setCollections(answer.value);
  }, [api]);
  return { collections, read };
}

/** How wide a card is where the screen has room, so that the next one peeks in. */
const CARD_WIDTH = 288;

/** The collections in Explore, as the dark cards that stand out among the posts. Shows nothing while none runs. */
export function ExploreCollections({ collections }: { collections: readonly Collection[] }) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const { width } = useWindowDimensions();
  if (collections.length === 0) return null;
  return (
    <View testID="explore-collections" style={{ gap: theme.space.md }}>
      <Text variant="title" role="heading">
        {intl.formatMessage({ id: "collections.title" })}
      </Text>
      <Rail align="stretch">
        {collections.map(({ id, title, sentence }) => {
          const name = inWords(title, intl.locale);
          const label = intl.formatMessage({ id: "collections.open" });
          return (
            <View key={id} style={{ width: Math.min(CARD_WIDTH, width - 4 * theme.layout.gutter) }}>
              <Panel surface="ink" gap="xl" fill>
                <View style={{ flexGrow: 1, gap: theme.space.sm }}>
                  <Text variant="headline" level={3}>
                    {name}
                  </Text>
                  <Text tone="muted">{inWords(sentence, intl.locale)}</Text>
                </View>
                <PillButton
                  arrow
                  label={label}
                  name={`${label}: ${name}`}
                  {...linkTo(collectionHref(id))}
                />
              </Panel>
            </View>
          );
        })}
      </Rail>
    </View>
  );
}
