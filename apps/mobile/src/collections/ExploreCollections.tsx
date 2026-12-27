import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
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

/** The collections above the topics in Explore. Shows nothing while none runs. */
export function ExploreCollections({ collections }: { collections: readonly Collection[] }) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  if (collections.length === 0) return null;
  return (
    <View testID="explore-collections" style={{ gap: theme.space.lg }}>
      <Text variant="title" role="heading">
        {intl.formatMessage({ id: "collections.title" })}
      </Text>
      {collections.map(({ id, title, sentence }) => {
        const name = inWords(title, intl.locale);
        const label = intl.formatMessage({ id: "collections.open" });
        return (
          <Panel key={id} gap="md">
            <Text variant="title" level={3}>
              {name}
            </Text>
            <Text>{inWords(sentence, intl.locale)}</Text>
            <PillButton label={label} name={`${label}: ${name}`} {...linkTo(collectionHref(id))} />
          </Panel>
        );
      })}
    </View>
  );
}
