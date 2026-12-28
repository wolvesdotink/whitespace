import { Checkbox, Notice, Panel, PillButton, Text } from "@whitespace/ui";
import { useCallback, useState } from "react";
import { useIntl } from "react-intl";
import { PostArea } from "../areas/PostArea";
import { PostCollections } from "../collections/OwnCollections";
import { ActionScreen } from "../components/ActionScreen";
import { isolate } from "../i18n/isolate";
import { ChangeNotice, useChange, useEntered } from "../members/useChange";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome, Post, PostPlaces } from "../session/controller";
import { mayHaveArrived, type PageKind } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { PostTopic } from "../topics/PostTopic";
import { Opening } from "./Opening";
import { PageChoice } from "./PageChoice";
import { type ChosenPages, hidesElsewhere, placesOf, readersOf, readPlacePage } from "./pages";

type Shown = {
  readonly post: Extract<Post, { kind: "text" }>;
  readonly now: PostPlaces;
  readonly pages: ChosenPages;
};

/** Reads the list of the own posts, the only one that says where each shows, until it holds the post. */
async function readShown(api: AccountApi, id: string): Promise<Outcome<Shown>> {
  let cursor: string | null = null;
  do {
    const answer = await api.readPosts(cursor);
    if (!answer.ok) return answer;
    const post = answer.value.posts.find((post) => post.id === id);
    if (post?.kind === "text" && post.places !== undefined) {
      const { organisation, project } = post.places;
      const pages = await Promise.all([
        organisation === null ? null : readPlacePage(api, "organisation", organisation),
        project === null ? null : readPlacePage(api, "project", project),
      ]);
      for (const page of pages) if (page?.ok === false) return page;
      const [first, second] = pages.map((page) => (page?.ok ? page.value : null));
      const chosen = { organisation: first ?? null, project: second ?? null };
      return { ok: true, value: { post, now: post.places, pages: chosen } };
    }
    cursor = answer.value.nextCursor;
  } while (cursor !== null);
  return { ok: false, problem: { kind: "post_gone" } };
}

/**
 * Where one of the account's own posts shows: on its profile, on the page of
 * an organisation, in a project. Every opening asks the hub, since an owner
 * or admin may have taken the post off meanwhile. Its topic and the
 * place it is about stand here too: a post that not everybody reads has no page
 * of its own to change them on.
 */
export function PostPlacesScreen({ api, id }: { api: AccountApi; id: string }) {
  const leave = useLeave("/profile");
  return (
    <Opening
      testID="post-pages"
      back={leave}
      read={useCallback(() => readShown(api, id), [api, id])}
    >
      {(shown) => <PlacesForm api={api} {...shown} leave={leave} />}
    </Opening>
  );
}

const PICKING_NONE: Readonly<Record<PageKind, boolean>> = { organisation: false, project: false };

function PlacesForm({
  api,
  post,
  leave,
  ...opened
}: Shown & { api: AccountApi; leave: () => void }) {
  const intl = useIntl();
  const { ownPosts, announcer } = storesFor(api);
  const [{ now, pages }, setSaved] = useState<Pick<Shown, "now" | "pages">>(opened);
  // After a refusal the hub knows something this list does not.
  const change = useChange(useCallback(() => ownPosts.markStale(), [ownPosts]));
  const [chosen, setChosen] = useEntered(change, pages);
  const [onTimeline, setOnTimeline] = useEntered(change, now.onTimeline);
  // Which picks are open: also a new pick is another choice than the one that failed.
  const [picking, setPicking] = useEntered(change, PICKING_NONE);
  // After a lost answer the hub may hold another choice than `now`.
  const [unsure, setUnsure] = useState(false);
  const [topic, setTopic] = useState(post.topic ?? null);
  const [area, setArea] = useState(post.area ?? null);
  const readAbout = async () => {
    const stands = await readShown(api, post.id);
    if (!stands.ok) return;
    setTopic(stands.value.post.topic ?? null);
    setArea(stands.value.post.area ?? null);
  };
  const wanted = placesOf(chosen, onTimeline);
  const same =
    wanted.organisation === now.organisation &&
    wanted.project === now.project &&
    wanted.onTimeline === now.onTimeline;
  const open = picking.organisation || picking.project;
  const before = readersOf(pages, now.onTimeline);
  const readers = readersOf(chosen, onTimeline);
  const hidden = hidesElsewhere(chosen.project);
  const send = async () => {
    const answer = await api.placePost(post.id, wanted);
    if (answer.ok) return answer;
    if (mayHaveArrived(answer.problem)) setUnsure(true);
    if (answer.problem.kind !== "not_placed") return answer;
    // The hub knows something of the pages that this form does not, so it goes back to what stands.
    const stands = await readShown(api, post.id);
    if (stands.ok) {
      setSaved(stands.value);
      setChosen(stands.value.pages);
      setOnTimeline(stands.value.now.onTimeline);
    }
    return answer;
  };
  const save = () =>
    change.run(send, () => {
      ownPosts.update(post.id, (current) =>
        current.kind === "text" ? { ...current, places: wanted, readers: null } : current,
      );
      // The hub says who reads it now.
      ownPosts.markStale();
      announcer.say("places.saved");
      leave();
    });
  const words = post.parts.find((part) => part.kind === "text")?.text;
  const date = intl.formatDate(new Date(post.publishedAt * 1000), { dateStyle: "long" });
  const choice = (kind: keyof ChosenPages) => (
    <PageChoice
      api={api}
      kind={kind}
      page={chosen[kind]}
      stands={now[kind] !== null}
      hidden={hidden && kind === "organisation"}
      editable={!change.busy}
      onOpen={(on) => setPicking((current) => ({ ...current, [kind]: on }))}
      onChoose={(page) => setChosen((current) => ({ ...current, [kind]: page }))}
    />
  );
  return (
    <ActionScreen
      testID="post-pages"
      back={leave}
      actions={
        <>
          <ChangeNotice change={change} />
          {readers === "everyone" && before !== "everyone" && (
            <Notice
              testID="becomes-public"
              text={intl.formatMessage(
                { id: `places.after.${before}` },
                { name: isolate(pages.project?.name ?? "") },
              )}
            />
          )}
          <PillButton
            variant="primary"
            label={intl.formatMessage({ id: "places.save" })}
            disabled={(same && !unsure) || open || change.busy}
            onPress={() => void save()}
          />
        </>
      }
    >
      <Panel gap="lg">
        <Text variant="title" role="heading">
          {intl.formatMessage({ id: "places.title" })}
        </Text>
        <Text tone="muted" numberOfLines={3}>
          {words === undefined ? date : `${date}: ${isolate(words)}`}
        </Text>
        <Checkbox
          label={intl.formatMessage({ id: "places.profile" })}
          checked={onTimeline}
          onChange={setOnTimeline}
          disabled={change.busy}
          hint={intl.formatMessage({ id: hidden ? "places.hidden" : "places.profileMeans" })}
        />
        {choice("organisation")}
        {choice("project")}
        {readers === "author" && (
          <Text aria-live="polite">{intl.formatMessage({ id: "places.nowhere" })}</Text>
        )}
      </Panel>
      <PostTopic
        api={api}
        post={post.id}
        topic={topic}
        named
        onChanged={setTopic}
        onFailed={readAbout}
      />
      <PostArea
        api={api}
        post={post.id}
        area={area}
        named
        onChanged={setArea}
        onFailed={readAbout}
      />
      <PostCollections api={api} post={post.id} />
    </ActionScreen>
  );
}
