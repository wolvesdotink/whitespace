// What an author sees of the collections in Explore: which ones show a post
// of theirs, and whether the Whitespace team may choose their posts at all.

import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { HeldChoice, type HeldSetting } from "../components/HeldChoice";
import { ChangeNotice, useChange } from "../members/useChange";
import { useLinkTo } from "../navigation/useLinkTo";
import { commentsHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome, OwnCollection } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { OWN_COLLECTIONS_PATH } from "./routes";
import { inWords } from "./words";

type Chosen = "yes" | "no";

const chosen = (keptOut: Outcome<boolean>): Outcome<Chosen> =>
  keptOut.ok ? { ok: true, value: keptOut.value ? "no" : "yes" } : keptOut;

/** Whether the team may choose the post `id` for a collection. */
const ofPost = (id: string): HeldSetting<Chosen> => ({
  choices: [
    { value: "yes", label: "collections.yes", holds: "collections.post.nowYes" },
    { value: "no", label: "collections.post.no", holds: "collections.post.nowNo" },
  ],
  read: async (api) => chosen(await api.readKeptOut(id)),
  save: async (api, wanted) => {
    const answer = await api.keepOut(id, wanted === "no");
    return answer.ok ? { ok: true, value: wanted } : answer;
  },
});

/** The choice for one post of the account, among what it can change of the post. */
export function PostCollections({ api, post }: { api: AccountApi; post: string }) {
  const [setting] = useState(() => ofPost(post));
  return (
    <Panel gap="lg">
      <HeldChoice
        api={api}
        setting={setting}
        question="collections.post.question"
        description={["collections.what", "collections.post.means"]}
        testID="post-collections"
      />
    </Panel>
  );
}

/** The account screen's way to `OwnCollectionsScreen`. */
export function CollectionsPanel({ disabled }: { disabled: boolean }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <Panel gap="lg">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "collections.mine.title" })}
      </Text>
      <Text>{intl.formatMessage({ id: "collections.mine.accountBody" })}</Text>
      <PillButton
        label={intl.formatMessage({ id: "collections.mine.link" })}
        {...linkTo(OWN_COLLECTIONS_PATH)}
        disabled={disabled}
      />
    </Panel>
  );
}

/**
 * The collections that show a post of the account, each with a way out for
 * the post, and the choice for all its posts. With `organisation`, those of
 * the organisation. One answer of the hub holds both, so the list is read
 * again with each change of the choice, which can empty it.
 */
export function OwnCollectionsScreen({
  api,
  organisation,
}: {
  api: AccountApi;
  organisation?: string;
}) {
  const intl = useIntl();
  const leave = useLeave(organisation === undefined ? "/account" : "/your-organisations");
  const [shown, setShown] = useState<readonly OwnCollection[] | null>(null);
  const [setting] = useState((): HeldSetting<Chosen> => {
    const read = async (api: AccountApi) => {
      const answer = await api.readOwnCollections(organisation);
      setShown(answer.ok ? answer.value.collections : null);
      return chosen(answer.ok ? { ok: true, value: answer.value.keptOut } : answer);
    };
    const voice = organisation !== undefined;
    return {
      choices: [
        {
          value: "yes",
          label: "collections.yes",
          holds: voice ? "collections.voice.nowYes" : "collections.mine.nowYes",
        },
        {
          value: "no",
          label: "collections.mine.no",
          holds: voice ? "collections.voice.nowNo" : "collections.mine.nowNo",
        },
      ],
      read,
      save: async (api, wanted) => {
        const answer = await api.keepAllOut(wanted === "no", organisation);
        return answer.ok ? read(api) : answer;
      },
    };
  });
  const words = organisation === undefined ? "mine" : "voice";
  return (
    <ActionScreen testID="own-collections" back={leave}>
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: `collections.${words}.title` })}
      </Text>
      <Text>{intl.formatMessage({ id: "collections.what" })}</Text>
      {shown !== null && (
        <Shown
          api={api}
          organisation={organisation}
          shown={shown}
          onOut={(post) =>
            setShown((now) => now?.filter(({ post_id }) => post_id !== post) ?? null)
          }
        />
      )}
      <Panel gap="lg">
        <HeldChoice
          api={api}
          setting={setting}
          question={`collections.${words}.question`}
          description={["collections.mine.means"]}
          testID="own-collections-choice"
        />
      </Panel>
    </ActionScreen>
  );
}

function Shown({
  api,
  organisation,
  shown,
  onOut,
}: {
  api: AccountApi;
  organisation: string | undefined;
  shown: readonly OwnCollection[];
  onOut: (post: string) => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const change = useChange(() => undefined);
  const list = useRef<FocusTarget>(null);
  const takeOut = (post: string) =>
    void change.run(
      () => api.keepOut(post, true, organisation),
      () => {
        onOut(post);
        storesFor(api).announcer.say("collections.mine.takenOut");
        // The button went with its collection.
        focus(list.current);
      },
    );
  return (
    <View ref={list} tabIndex={-1} style={{ gap: theme.space.lg }} testID="own-collections-list">
      {shown.length === 0 && (
        <Text>
          {intl.formatMessage({
            id: organisation === undefined ? "collections.mine.none" : "collections.voice.none",
          })}
        </Text>
      )}
      {shown.map(({ id, title, sentence, ends_at, post_id }) => {
        const name = inWords(title, intl.locale);
        const button = (label: string) => ({ label, name: `${label}: ${name}` });
        return (
          <Panel key={`${id} ${post_id}`} gap="md">
            <Text variant="title" level={2}>
              {name}
            </Text>
            <Text>{inWords(sentence, intl.locale)}</Text>
            <Text tone="muted">
              {intl.formatMessage({ id: "collections.until" }, { date: new Date(ends_at * 1000) })}
            </Text>
            <PillButton
              {...button(intl.formatMessage({ id: "collections.mine.seePost" }))}
              {...linkTo(
                commentsHref(post_id, organisation ?? api.account, undefined, organisation),
              )}
            />
            <PillButton
              {...button(intl.formatMessage({ id: "collections.mine.takeOut" }))}
              onPress={() => takeOut(post_id)}
              disabled={change.busy}
            />
            <Text variant="caption" tone="muted">
              {intl.formatMessage({ id: "collections.mine.takeOutMeans" })}
            </Text>
          </Panel>
        );
      })}
      <ChangeNotice change={change} />
    </View>
  );
}
