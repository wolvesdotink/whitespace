import { Panel, PillButton, Text } from "@whitespace/ui";
import { useLocales } from "expo-localization";
import { useCallback, useMemo } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { Choices } from "../components/Choices";
import { HeldChoice } from "../components/HeldChoice";
import { ProblemNotice } from "../components/ProblemNotice";
import { deviceLanguages } from "../compose/rules";
import { ChangeNotice, useChange, useEntered } from "../members/useChange";
import { useRead } from "../money/useRead";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { isTopic, TOPIC_NAMES, TOPICS, type Topic } from "../topics/topics";
import {
  BAND_NAMES,
  type DirectoryWords,
  LANGUAGES_MOST,
  namedLanguage,
  type OwnDirectoryEntry,
  offeredLanguages,
  TOPICS_MOST,
  WORK,
} from "./directory";
import { requestsFrom } from "./RequestsScreen";
import { DIRECTORY_PATH } from "./routes";

const OWN_REQUESTS_FROM = requestsFrom(null);

/** `all` without `item`, or with it behind them. */
const toggled = <T,>(all: readonly T[], item: T): readonly T[] =>
  all.includes(item) ? all.filter((one) => one !== item) : [...all, item];

/**
 * What the account says in the directory: joining it, changing the entry and
 * leaving. Before the person joins, the page shows the band that others will
 * read, and says that they read it nowhere else.
 */
export function DirectoryEntryScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const leave = useLeave(DIRECTORY_PATH);
  const read = useCallback(() => api.collaborations.readOwnEntry(), [api]);
  const [own, again] = useRead(read, false);
  if (own?.ok) return <EntryForm {...{ api, own: own.value, again, leave }} />;
  return (
    <ActionScreen testID="directory-entry" back={leave}>
      {own === null ? (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "collaborations.directory.entry.loading" })}
        </Text>
      ) : (
        <ProblemNotice
          problem={own.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void again(),
          }}
        />
      )}
    </ActionScreen>
  );
}

function EntryForm({
  api,
  own: { entry, band },
  again,
  leave,
}: {
  api: AccountApi;
  own: OwnDirectoryEntry;
  again: () => Promise<unknown>;
  leave: () => void;
}) {
  const intl = useIntl();
  const locales = useLocales();
  const { announcer } = storesFor(api);
  const change = useChange(() => {});
  const { busy, failed } = change;
  const lost = failed !== null && failed.again !== null;
  const device = useMemo(
    () => deviceLanguages(locales.map(({ languageTag }) => languageTag)),
    [locales],
  );
  const [{ topics, languages, work }, enter] = useEntered<{
    readonly topics: readonly Topic[];
    readonly languages: readonly string[];
    readonly work: DirectoryWords["work"] | null;
  }>(change, {
    topics: entry?.topics.filter(isTopic) ?? [],
    languages: (entry?.languages ?? device.slice(0, 1)).filter(
      (code) => namedLanguage(code, intl.locale) !== null,
    ),
    work: entry?.work ?? null,
  });
  const offered = useMemo(
    () => offeredLanguages([...device, ...(entry?.languages ?? [])], intl.locale),
    [device, entry, intl.locale],
  );
  const joined = entry != null;
  const told = (said: "joined" | "saved" | "left") => {
    announcer.say(`collaborations.directory.said.${said}`);
    void again();
  };
  const save = () => {
    if (work === null) return;
    const words = { topics: [...topics], languages: [...languages], work };
    void change.run(
      () => api.collaborations.joinDirectory(words),
      () => told(joined ? "saved" : "joined"),
    );
  };
  /** A set of buttons, of which up to `most` can be on. */
  const several = <T extends string>(
    of: "topics" | "languages",
    most: number,
    chosen: readonly T[],
    choices: readonly { readonly key: T; readonly label: string }[],
    set: (next: readonly T[]) => void,
  ) => (
    <Choices
      testID={`entry-${of}`}
      question={intl.formatMessage({ id: `collaborations.directory.entry.${of}` })}
      description={[intl.formatMessage({ id: "collaborations.directory.entry.most" }, { most })]}
    >
      {choices.map(({ key, label }) => {
        const on = chosen.includes(key);
        return (
          <PillButton
            key={key}
            label={label}
            variant={on ? "primary" : "outline"}
            active={on}
            onPress={() => set(toggled(chosen, key))}
            disabled={busy || (!on && chosen.length >= most)}
          />
        );
      })}
    </Choices>
  );
  const ready = topics.length > 0 && languages.length > 0 && work !== null;
  return (
    <ActionScreen
      testID="directory-entry"
      back={leave}
      backDisabled={busy}
      actions={
        <>
          <ChangeNotice change={change} />
          {joined && (
            <PillButton
              label={intl.formatMessage({ id: "collaborations.directory.entry.leave" })}
              onPress={() => void change.run(api.collaborations.leaveDirectory, () => told("left"))}
              disabled={busy}
            />
          )}
          {!lost && (
            <PillButton
              variant="primary"
              label={intl.formatMessage({
                id: `collaborations.directory.entry.${busy ? "saving" : joined ? "save" : "join"}`,
              })}
              onPress={save}
              disabled={busy || !ready}
            />
          )}
        </>
      }
    >
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "collaborations.directory.own" })}
      </Text>
      <Text testID="entry-now">
        {intl.formatMessage({
          id: `collaborations.directory.entry.${joined ? "isIn" : "isOut"}`,
        })}
      </Text>
      <Panel>
        <Text variant="label" level={2}>
          {intl.formatMessage({ id: "collaborations.directory.entry.band" })}
        </Text>
        <Text testID="entry-band">{intl.formatMessage({ id: BAND_NAMES[band] })}</Text>
        <Text tone="muted">
          {intl.formatMessage({ id: "collaborations.directory.entry.bandMeans" })}
        </Text>
      </Panel>
      <Panel gap="lg">
        {several(
          "topics",
          TOPICS_MOST,
          topics,
          TOPICS.map((key) => ({ key, label: intl.formatMessage({ id: TOPIC_NAMES[key] }) })),
          (next) => enter((now) => ({ ...now, topics: next })),
        )}
        {several(
          "languages",
          LANGUAGES_MOST,
          languages,
          offered.map(({ code, name }) => ({ key: code, label: name })),
          (next) => enter((now) => ({ ...now, languages: next })),
        )}
        <Choices
          testID="entry-work"
          question={intl.formatMessage({ id: "collaborations.directory.entry.work" })}
        >
          {WORK.map((key) => (
            <PillButton
              key={key}
              label={intl.formatMessage({ id: `collaborations.directory.work.${key}` })}
              variant={work === key ? "primary" : "outline"}
              active={work === key}
              onPress={() => enter((now) => ({ ...now, work: key }))}
              disabled={busy}
            />
          ))}
        </Choices>
        <Text tone="muted">{intl.formatMessage({ id: "collaborations.directory.entry.bio" })}</Text>
      </Panel>
      <Panel gap="lg">
        <HeldChoice
          api={api}
          setting={OWN_REQUESTS_FROM}
          question="collaborations.from.question"
          description={["collaborations.directory.entry.from"]}
          testID="requests-from"
        />
      </Panel>
    </ActionScreen>
  );
}
