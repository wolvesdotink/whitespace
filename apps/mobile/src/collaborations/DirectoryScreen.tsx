import { Panel, PillButton, Text } from "@whitespace/ui";
import { useLocales } from "expo-localization";
import { useFocusEffect } from "expo-router";
import { useCallback, useMemo, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { Choice } from "../components/Choice";
import { PagedEntries } from "../components/PagedEntries";
import { deviceLanguages } from "../compose/rules";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import { personByline, personName } from "../people/PeopleList";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { type Person, storesFor, useLeaveOut, withBylines } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { isTopic, TOPIC_NAMES, TOPICS } from "../topics/topics";
import {
  BAND_NAMES,
  BANDS,
  type DirectoryPerson,
  namedLanguage,
  offeredLanguages,
  type Wanted,
} from "./directory";
import { askHref, DIRECTORY_ENTRY_PATH, REQUESTS_PATH } from "./routes";

const WORDS = {
  loading: "collaborations.directory.loading",
  empty: "collaborations.directory.empty",
  rule: "collaborations.directory.rule",
  more: "collaborations.directory.more",
  loadingMore: "collaborations.directory.loadingMore",
} as const;

type Entry = Person & { readonly says: DirectoryPerson };

const accountOf = ({ id }: Entry) => id;

/**
 * The people who are open to work together, in the order the hub gives them,
 * which is the same for everybody and changes each day. Each leads to their
 * page, which has the report of their bio, and to the form that asks them, or
 * says that this account cannot.
 */
export function DirectoryScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave(REQUESTS_PATH);
  const locales = useLocales();
  const { blockStore } = storesFor(api);
  const [wanted, setWanted] = useState<Wanted>({
    topic: null,
    language: null,
    work: null,
    band: null,
  });
  const list = useMemo(
    () =>
      new PagedList<Entry>(async (cursor) => {
        const page = await api.collaborations.readDirectory(wanted, cursor);
        if (!page.ok) return page;
        const { items, nextCursor } = page.value;
        const says = new Map(items.map((person) => [person.account, person]));
        const named = await withBylines(api, { accounts: [...says.keys()], nextCursor });
        if (!named.ok) return named;
        const entries = named.value.items.flatMap((person) => {
          const own = says.get(person.id);
          return own === undefined ? [] : [{ ...person, says: own }];
        });
        return { ok: true, value: { items: entries, nextCursor } };
      }),
    [api, wanted],
  );
  useLeaveOut(blockStore, list, accountOf);
  useFocusEffect(useCallback(() => void list.load(), [list]));
  const languages = useMemo(
    () => offeredLanguages(deviceLanguages(locales.map((l) => l.languageTag)), intl.locale),
    [locales, intl.locale],
  );
  const own = linkTo(DIRECTORY_ENTRY_PATH);
  /** One filter: what it is set to, and its choices, with the one that takes everybody. */
  const filter = <K extends keyof Wanted>(
    of: K,
    choices: readonly { readonly key: Exclude<Wanted[K], null>; readonly label: string }[],
  ) => {
    const any = intl.formatMessage({ id: `collaborations.directory.any.${of}` });
    const chosen = choices.find(({ key }) => key === wanted[of])?.label;
    return (
      <Choice<Exclude<Wanted[K], null> | null>
        testID={`directory-${of}`}
        chosen={
          chosen === undefined
            ? any
            : intl.formatMessage({ id: `collaborations.directory.only.${of}` }, { chosen })
        }
        change={intl.formatMessage({ id: `collaborations.directory.change.${of}` })}
        choices={[{ key: null, label: any }, ...choices]}
        editable
        onChoose={(key) => setWanted({ ...wanted, [of]: key })}
      />
    );
  };
  return (
    <ActionScreen testID="directory" back={leave}>
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: "collaborations.directory.title" })}
      </Text>
      <Text>{intl.formatMessage({ id: "collaborations.directory.intro" })}</Text>
      <PillButton
        {...own}
        label={intl.formatMessage({ id: "collaborations.directory.own" })}
        onPress={() => {
          // The entry can change there, and the person looks for it here.
          list.markStale();
          own.onPress();
        }}
      />
      <Panel gap="lg">
        {filter(
          "topic",
          TOPICS.map((key) => ({ key, label: intl.formatMessage({ id: TOPIC_NAMES[key] }) })),
        )}
        {filter(
          "language",
          languages.map(({ code, name }) => ({ key: code, label: name })),
        )}
        {filter(
          "work",
          (["paid", "unpaid"] as const).map((key) => ({
            key,
            label: intl.formatMessage({ id: `collaborations.directory.work.${key}` }),
          })),
        )}
        {filter(
          "band",
          BANDS.map((key) => ({ key, label: intl.formatMessage({ id: BAND_NAMES[key] }) })),
        )}
      </Panel>
      <PagedEntries list={list} words={WORDS} testID="directory">
        {(person) => <PersonPanel person={person} own={person.id === api.account} />}
      </PagedEntries>
    </ActionScreen>
  );
}

function PersonPanel({ person, own }: { person: Entry; own: boolean }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { byline, says } = person;
  const { askToWork: ask } = NAMED_LABELS;
  const bio = byline.kind === "profile" ? byline.profile.bio : null;
  const topics = says.topics
    .filter(isTopic)
    .map((key) => intl.formatMessage({ id: TOPIC_NAMES[key] }));
  const languages = says.languages.flatMap((code) => namedLanguage(code, intl.locale) ?? []);
  return (
    <Panel testID="directory-person">
      <BylineView byline={personByline(person, intl, linkTo)} />
      {bio != null && bio !== "" && <Text>{bio}</Text>}
      {topics.length > 0 && <Text>{intl.formatList(topics)}</Text>}
      {languages.length > 0 && (
        <Text tone="muted">
          {intl.formatMessage(
            { id: "collaborations.directory.speaks" },
            { languages: intl.formatList(languages) },
          )}
        </Text>
      )}
      <Text tone="muted">
        {intl.formatMessage({ id: `collaborations.directory.looksFor.${says.work}` })}
      </Text>
      <Text tone="muted">{intl.formatMessage({ id: BAND_NAMES[says.band] })}</Text>
      {says.reachable && byline.kind === "profile" && (
        <PillButton
          {...linkTo(askHref(byline.profile.handle))}
          label={intl.formatMessage({ id: ask.label })}
          name={intl.formatMessage({ id: ask.name }, { name: isolate(personName(person, intl)) })}
        />
      )}
      {!says.reachable && !own && (
        <Text>{intl.formatMessage({ id: "collaborations.directory.notYou" })}</Text>
      )}
    </Panel>
  );
}
