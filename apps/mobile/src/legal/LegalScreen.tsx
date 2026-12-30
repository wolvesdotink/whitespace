import type { components } from "@whitespace/api-client";
import type { MessageId } from "@whitespace/i18n";
import { Panel, Text, TextLink, useTheme } from "@whitespace/ui";
import { Stack } from "expo-router";
import { useIntl } from "react-intl";
import { Linking, Platform, View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLeave } from "../people/useLeave";
import { OpenReportLink } from "./LegalLinks";
import type { LegalDocument } from "./routes";
import { type LegalText, useLegalText } from "./useLegalText";

type Run = components["schemas"]["LegalRun"];

/** One of the operator's texts, or the word that there is none. */
export function LegalScreen({ document, title }: { document: LegalDocument; title: MessageId }) {
  const intl = useIntl();
  const leave = useLeave();
  const { state, retry } = useLegalText(document);
  return (
    <ActionScreen testID="legal-text" back={leave}>
      <Stack.Screen options={{ title: intl.formatMessage({ id: title }) }} />
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: title })}
      </Text>
      <Panel gap="lg">
        {state.kind === "loading" && (
          <Text aria-live="polite">{intl.formatMessage({ id: "legal.loading" })}</Text>
        )}
        {state.kind === "none" && (
          <Text>
            {intl.formatMessage({ id: document === "support" ? "legal.noSupport" : "legal.none" })}
          </Text>
        )}
        {state.kind === "error" && (
          <ProblemNotice
            problem={state.problem}
            action={{ label: intl.formatMessage({ id: "common.tryAgain" }), onPress: retry }}
          />
        )}
        {state.kind === "ready" && <LegalBody text={state.text} />}
        {document === "contact" && <OpenReportLink />}
      </Panel>
    </ActionScreen>
  );
}

/** A text with the day it applies from. An `agreed` one is there in the language the person read. */
export function LegalBody({ text, agreed = false }: { text: LegalText; agreed?: boolean }) {
  const intl = useIntl();
  const theme = useTheme();
  // Gives a screen reader on the web its voice. React Native's types lack it.
  const spoken: Record<string, unknown> = { lang: text.language };
  // In UTC, so the day stays the one the operator wrote.
  const day = { dateStyle: "long", timeZone: "UTC" } as const;
  const date = intl.formatDate(`${text.applies_from}T00:00:00Z`, day);
  return (
    <>
      <Text tone="muted">{intl.formatMessage({ id: "legal.appliesFrom" }, { date })}</Text>
      {!agreed && !intl.locale.startsWith(text.language) && (
        <Text tone="muted">
          {intl.formatMessage({ id: "legal.onlyIn" }, { language: text.language })}
        </Text>
      )}
      <View {...spoken} style={{ gap: theme.space.lg }}>
        {text.blocks.map((block, index) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: the blocks of a text never move.
          <Block key={index} block={block} />
        ))}
      </View>
    </>
  );
}

function Block({ block }: { block: components["schemas"]["LegalBlock"] }) {
  const theme = useTheme();
  switch (block.kind) {
    case "heading":
      return (
        <Text variant="title" level={2}>
          {block.text}
        </Text>
      );
    case "subheading":
      return (
        <Text variant="label" level={3}>
          {block.text}
        </Text>
      );
    case "paragraph":
      return <Runs runs={block.runs} />;
    case "list":
      return (
        <View role="list" style={{ gap: theme.space.sm }}>
          {block.items.map((runs, index) => (
            <View
              // biome-ignore lint/suspicious/noArrayIndexKey: the items of a list never move.
              key={index}
              role="listitem"
              style={{ flexDirection: "row", gap: theme.space.sm }}
            >
              <Text tone="muted" aria-hidden>
                {"•"}
              </Text>
              <View style={{ flexShrink: 1 }}>
                <Runs runs={runs} />
              </View>
            </View>
          ))}
        </View>
      );
  }
}

// The hub refuses other addresses too, but an anchor to `javascript:` would
// run code in the app's origin, and one with a user name hides its host, so
// the app does not take the hub's word.
const ADDRESS =
  /^(?:https:\/\/[a-z0-9][a-z0-9.-]*(?::\d+)?(?:[/?#]|$)|(?:mailto|tel):(?=.))[\x21-\x5b\x5d-\x7e]*$/i;

/** Leaves the app for `href`. A new tab for an email address would stay empty. */
function openAddress(href: string): void {
  if (Platform.OS === "web" && !/^https:/i.test(href)) window.location.assign(href);
  else void Linking.openURL(href).catch(() => undefined);
}

/** A text with its links. A link to any other kind of address shows as text. */
function Runs({ runs }: { runs: readonly Run[] }) {
  return (
    <Text>
      {runs.map(({ text, href }, index) =>
        href != null && ADDRESS.test(href) ? (
          <TextLink
            // biome-ignore lint/suspicious/noArrayIndexKey: the runs of a text never move.
            key={index}
            href={href}
            onPress={() => openAddress(href)}
          >
            {text}
          </TextLink>
        ) : (
          text
        ),
      )}
    </Text>
  );
}
