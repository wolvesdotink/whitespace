import type { MessageId } from "@whitespace/i18n";
import { excerptOf, Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { CommentAction } from "../comments/CommentAction";
import { commentState } from "../comments/OwnComments";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { type EntriesWords, PagedEntries } from "../components/PagedEntries";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { VOICES_OFFERED } from "../members/offered";
import { Section } from "../members/Section";
import { MESSAGES_OFFERED } from "../messages/offered";
import { GIVEN_PATH } from "../money/routes";
import { useLinkTo } from "../navigation/useLinkTo";
import { organisationPostsHref } from "../organisations/routes";
import { edits } from "../organisations/voiceMenu";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { dateOf } from "../statements/sentences";
import { DEVICES_PATH } from "./devices";
import {
  type DeviceEntry,
  type DeviceEntryMeta,
  PUBLISHED_KINDS,
  type PublishedKind,
} from "./published";

type Words = EntriesWords & {
  readonly title: MessageId;
  readonly question: MessageId;
  readonly deleted: MessageId;
  readonly failed: MessageId;
};

const PAGES = {
  rule: null,
  loading: "devices.published.loading",
  more: "devices.published.more",
  loadingMore: "devices.published.loading",
} as const;

const WORDS: Record<PublishedKind, Words> = {
  posts: {
    ...PAGES,
    title: "devices.published.posts",
    empty: "devices.published.noPosts",
    question: "postMenu.confirm",
    deleted: "postMenu.deleted",
    failed: "devices.published.failed",
  },
  comments: {
    ...PAGES,
    title: "devices.published.comments",
    empty: "devices.published.noComments",
    question: "commentMenu.confirm",
    deleted: "commentMenu.deleted",
    failed: "devices.published.failed",
  },
  stories: {
    ...PAGES,
    title: "devices.published.stories",
    empty: "devices.published.noStories",
    question: "stories.deleteConfirm",
    deleted: "stories.deleted",
    failed: "devices.published.failedStories",
  },
};

/** How much of an entry's words its panel shows, and how much names its buttons. */
const EXCERPT = 280;
const NAME = 40;

/** What the device with the key id `device` published, for whoever blocked it: each to open and to delete. */
export function PublishedScreen({ api, device }: { api: AccountApi; device: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave(DEVICES_PATH);
  const { devices, organisations } = storesFor(api);
  const signedInAt = useSnapshot(devices).meta?.devices.find(({ id }) => id === device)?.signedInAt;
  const voices = useSnapshot(organisations).items.filter(({ role }) => edits(role));
  useEffect(() => {
    void devices.load();
    if (VOICES_OFFERED) void organisations.load();
  }, [devices, organisations]);
  const say = (id: MessageId) => intl.formatMessage({ id });
  return (
    <ActionScreen testID="device-content" back={leave}>
      <Text variant="headline" level={1}>
        {say("devices.published.title")}
      </Text>
      {signedInAt !== undefined && (
        <Text>{intl.formatMessage({ id: "devices.signedIn" }, { date: dateOf(signedInAt) })}</Text>
      )}
      <Text>{say("devices.published.intro")}</Text>
      {PUBLISHED_KINDS.map((kind) => (
        <PublishedPart key={kind} api={api} device={device} kind={kind} />
      ))}
      <Section title={say("devices.published.elsewhere")}>
        {MESSAGES_OFFERED && <Text>{say("devices.published.messages")}</Text>}
        <Text>{say("devices.published.removed")}</Text>
        <PillButton label={say("statements.link")} {...linkTo("/decisions")} />
        <Text>{say("devices.published.money")}</Text>
        <PillButton label={say("money.given.title")} {...linkTo(GIVEN_PATH)} />
        {voices.length > 0 && <Text>{say("devices.published.organisations")}</Text>}
        {voices.map(({ id, name }) => (
          <PillButton
            key={id}
            label={intl.formatMessage(
              { id: "devices.published.organisation" },
              { name: isolate(name ?? say("places.unnamed")) },
            )}
            {...linkTo(organisationPostsHref(id))}
          />
        ))}
        <Text>{say("devices.published.changes")}</Text>
      </Section>
    </ActionScreen>
  );
}

/** The posts, the comments or the stories. */
function PublishedPart({
  api,
  device,
  kind,
}: {
  api: AccountApi;
  device: string;
  kind: PublishedKind;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { ownPosts, highlights, ownStories, announcer } = storesFor(api);
  const start = useRef<FocusTarget>(null);
  const [list] = useState(
    () =>
      new PagedList<DeviceEntry, DeviceEntryMeta>((cursor) =>
        api.readPublished(device, kind, cursor),
      ),
  );
  const failed = useSnapshot(list).meta?.failed === true;
  useEffect(() => {
    void list.load();
  }, [list]);
  const words = WORDS[kind];
  const remove = async (id: string) => {
    const answer = await DELETE[kind](api, id);
    if (!answer.ok) return answer;
    list.filter((entry) => entry.id !== id);
    ownPosts.filter((post) => post.id !== id);
    highlights.filter((post) => post.id !== id);
    ownStories.drop(id);
    // The focused button left with its entry.
    focus(start.current);
    announcer.say(words.deleted);
    // The hub names at most 50 stories and has no next page: the read brings the others.
    if (kind === "stories") void list.refresh();
    return { ok: true } as const;
  };
  return (
    <Section title={intl.formatMessage({ id: words.title })} start={start}>
      <PagedEntries
        list={list}
        words={failed ? { ...words, empty: null } : words}
        testID={`device-${kind}`}
      >
        {({ id, text, at, href, state }) => {
          const date = at === null ? null : dateOf(at);
          const shown =
            text === null
              ? intl.formatMessage({ id: "devices.published.unknown" })
              : text === ""
                ? intl.formatMessage({ id: "devices.published.wordless" })
                : text;
          const name = isolate(excerptOf(shown.replace(/\s+/g, " "), NAME));
          return (
            <Panel gap="md" testID="published">
              {date !== null && (
                <Text variant="caption" tone="muted">
                  {intl.formatMessage({ id: "devices.published.at" }, { date })}
                </Text>
              )}
              <Text>{excerptOf(shown, EXCERPT)}</Text>
              {state !== undefined && (
                <Text tone="muted">{intl.formatMessage({ id: commentState(state) })}</Text>
              )}
              {href !== null && (
                <PillButton
                  label={intl.formatMessage({ id: NAMED_LABELS.openPublished.label })}
                  name={intl.formatMessage({ id: NAMED_LABELS.openPublished.name }, { text: name })}
                  {...linkTo(href)}
                />
              )}
              <CommentAction
                labels={NAMED_LABELS.deletePublished}
                values={{ text: name }}
                question={words.question}
                run={() => remove(id)}
              />
            </Panel>
          );
        }}
      </PagedEntries>
      {failed && <Text>{intl.formatMessage({ id: words.failed })}</Text>}
    </Section>
  );
}

const DELETE = {
  posts: (api: AccountApi, id: string) => api.deletePost(id),
  comments: (api: AccountApi, id: string) => api.deleteComment(id),
  stories: (api: AccountApi, id: string) => api.deleteStory(id),
} as const;
