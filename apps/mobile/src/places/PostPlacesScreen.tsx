import { Checkbox, Notice, Panel, PillButton, Text } from "@whitespace/ui";
import { useCallback, useState } from "react";
import { useIntl } from "react-intl";
import { PostArea } from "../areas/PostArea";
import { PostCollections } from "../collections/OwnCollections";
import { ActionScreen } from "../components/ActionScreen";
import type { Speaker } from "../compose/voices";
import { isolate } from "../i18n/isolate";
import { managesPage } from "../members/api";
import { ChangeNotice, useChange, useEntered } from "../members/useChange";
import { isPublic } from "../organisations/api";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome, Post, PostPlaces } from "../session/controller";
import { mayHaveArrived, type PageKind, pageRefusal } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { PostTopic } from "../topics/PostTopic";
import { Opening } from "./Opening";
import { PageChoice } from "./PageChoice";
import { type ChosenPages, hidesElsewhere, placesOf, readersOf, readPlacePage } from "./pages";

/** The organisation that a post is by. */
type Voice = Omit<Speaker, "language">;

type Shown = {
  readonly post: Extract<Post, { kind: "text" }>;
  readonly now: PostPlaces;
  readonly pages: ChosenPages;
  readonly voice: Voice | null;
};

const cannot = (why: "place" | "not_public") =>
  ({ ok: false, problem: { kind: "voice", why } }) as const;

/** The organisation, if the account decides about its posts and people see them. */
async function readVoice(api: AccountApi, id: string): Promise<Outcome<Voice>> {
  const page = await api.organisations.read(id);
  if (!page.ok) return pageRefusal(page.problem) === "not_found" ? cannot("place") : page;
  const { name, role } = page.value;
  if (role === "member") return cannot("place");
  if (!isPublic(page.value)) return cannot("not_public");
  return { ok: true, value: { id, name, manages: managesPage({ role }) } };
}

/**
 * Reads the list of the own posts, or of those by `organisation`, the only one
 * that says where each shows, until it holds the post.
 */
async function readShown(
  api: AccountApi,
  id: string,
  organisation: string | undefined,
): Promise<Outcome<Shown>> {
  const by = organisation === undefined ? null : await readVoice(api, organisation);
  if (by?.ok === false) return by;
  const voice = by?.value ?? null;
  let cursor: string | null = null;
  do {
    const answer = await api.readPosts(cursor, organisation);
    if (!answer.ok) return answer;
    const post = answer.value.posts.find((post) => post.id === id);
    if (post?.kind === "text" && post.places !== undefined) {
      const { organisation, project } = post.places;
      const pages = await Promise.all([
        organisation === null ? null : readPlacePage(api, "organisation", organisation),
        project === null ? null : readPlacePage(api, "project", project, voice?.id),
      ]);
      for (const page of pages) {
        if (page?.ok !== false) continue;
        // An editor whom the organisation did not name for this project.
        return pageRefusal(page.problem) === "organisation_not_found" ? cannot("place") : page;
      }
      const [first, second] = pages.map((page) => (page?.ok ? page.value : null));
      const chosen = { organisation: first ?? null, project: second ?? null };
      return { ok: true, value: { post, now: post.places, pages: chosen, voice } };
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
 * of its own to change them on. With `organisation` the post is in its voice
 * and stands on its page and in one of its projects. An editor changes the
 * project alone, among those for which it named them.
 */
export function PostPlacesScreen({
  api,
  id,
  organisation,
}: {
  api: AccountApi;
  id: string;
  organisation?: string | undefined;
}) {
  const leave = useLeave(
    organisation === undefined ? "/profile" : `/organisation-posts/${organisation}`,
  );
  return (
    <Opening
      testID="post-pages"
      back={leave}
      read={useCallback(() => readShown(api, id, organisation), [api, id, organisation])}
    >
      {(shown) => <PlacesForm api={api} {...shown} leave={leave} />}
    </Opening>
  );
}

const PICKING_NONE: Readonly<Record<PageKind, boolean>> = { organisation: false, project: false };

function PlacesForm({
  api,
  post,
  voice,
  leave,
  ...opened
}: Shown & { api: AccountApi; leave: () => void }) {
  const intl = useIntl();
  const { ownPosts, voicePosts, announcer } = storesFor(api);
  const list = voice === null ? ownPosts : voicePosts.get(voice.id);
  const [{ now, pages }, setSaved] = useState<Pick<Shown, "now" | "pages">>(opened);
  // After a refusal the hub knows something this list does not.
  const change = useChange(useCallback(() => list?.markStale(), [list]));
  const [chosen, setChosen] = useEntered(change, pages);
  const [onTimeline, setOnTimeline] = useEntered(change, now.onTimeline);
  // Which picks are open: also a new pick is another choice than the one that failed.
  const [picking, setPicking] = useEntered(change, PICKING_NONE);
  // After a lost answer the hub may hold another choice than `now`.
  const [unsure, setUnsure] = useState(false);
  const [topic, setTopic] = useState(post.topic ?? null);
  const [area, setArea] = useState(post.area ?? null);
  const readAbout = async () => {
    const stands = await readShown(api, post.id, voice?.id);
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
    const answer = await api.placePost(post.id, wanted, voice?.id);
    if (answer.ok) return answer;
    if (mayHaveArrived(answer.problem)) setUnsure(true);
    if (answer.problem.kind !== "not_placed") return answer;
    // The hub knows something of the pages that this form does not, so it goes back to what stands.
    const stands = await readShown(api, post.id, voice?.id);
    if (stands.ok) {
      setSaved(stands.value);
      setChosen(stands.value.pages);
      setOnTimeline(stands.value.now.onTimeline);
    }
    return answer;
  };
  const save = () =>
    change.run(send, () => {
      list?.update(post.id, (current) =>
        current.kind === "text" ? { ...current, places: wanted, readers: null } : current,
      );
      // The hub says who reads it now.
      list?.markStale();
      announcer.say("places.saved");
      leave();
    });
  const name = isolate(voice?.name ?? "");
  const words = post.parts.find((part) => part.kind === "text")?.text;
  const date = intl.formatDate(new Date(post.publishedAt * 1000), { dateStyle: "long" });
  const choice = (kind: keyof ChosenPages) => (
    <PageChoice
      api={api}
      kind={kind}
      voice={voice === null ? null : { ...voice, language: null }}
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
                {
                  id:
                    before === "author" && voice ? "places.after.voice" : `places.after.${before}`,
                },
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
        {(voice === null || voice.manages) && (
          <Checkbox
            label={intl.formatMessage(
              { id: voice === null ? "places.profile" : "places.voice.profile" },
              { name },
            )}
            checked={onTimeline}
            onChange={setOnTimeline}
            disabled={change.busy}
            hint={intl.formatMessage(
              {
                id: hidden
                  ? "places.hidden"
                  : voice === null
                    ? "places.profileMeans"
                    : "places.voice.profileMeans",
              },
              { name },
            )}
          />
        )}
        {voice === null && choice("organisation")}
        {choice("project")}
        {readers === "author" && (
          <Text aria-live="polite">
            {intl.formatMessage({ id: voice === null ? "places.nowhere" : "places.voiceNowhere" })}
          </Text>
        )}
      </Panel>
      <PostTopic
        api={api}
        post={post.id}
        topic={topic}
        organisation={voice?.id}
        named
        onChanged={setTopic}
        onFailed={readAbout}
      />
      <PostArea
        api={api}
        post={post.id}
        area={area}
        organisation={voice?.id}
        named
        onChanged={setArea}
        onFailed={readAbout}
      />
      {voice === null && <PostCollections api={api} post={post.id} />}
    </ActionScreen>
  );
}
