// What a signed-in account's screens share, in memory, for as long as the
// session hands out the same account API. A new sign-in, another account or
// a reload starts from nothing.

import { useEffect, useSyncExternalStore } from "react";
import { RequestLists } from "../collaborations/requests";
import { type Device, type DeviceList, devicesList } from "../devices/devices";
import { ReplacementStore } from "../devices/replacement";
import { TakeoverStore } from "../devices/takeover";
import { AddressWatch } from "../email/known";
import type { SeenUntil } from "../feed/rules";
import type { Pictured, PublicWords } from "../members/api";
import { PROJECTS_OFFERED, VOICES_OFFERED } from "../members/offered";
import { ConversationStore } from "../messages/store";
import { type NotificationEntry, readNotificationsPage } from "../notifications/notifications";
import { NewNotifications } from "../notifications/seen";
import type { OrganisationEntry } from "../organisations/api";
import { type Passkey, type PasskeyList, passkeyList } from "../passkeys/passkeys";
import { PushStore } from "../push/push";
import type { ReportDraft } from "../report/report";
import { type ReportEntry, readReportsPage } from "../reports/reports";
import type {
  AccountApi,
  AccountsPage,
  Outcome,
  Post,
  PostsPage,
  PublicProfile,
  ReaderApi,
  VisitorApi,
} from "../session/controller";
import { type PageKind, pageRefusal } from "../session/problems";
import { readStatementsPage, type StatementEntry } from "../statements/read";
import { keptImages } from "../stories/localPicture";
import { OpenedStories } from "../stories/opened";
import { forgetRefused, unblocked } from "./afterBlock";
import { Announcer } from "./announcer";
import { BlockStore } from "./blocks";
import {
  type Draft,
  DraftStore,
  type DraftToShare,
  type PartToDeliver,
  platformClock,
  unfinished,
} from "./draft";
import { FollowStore } from "./follows";
import { HighlightKeeper } from "./highlights";
import { ImageStore } from "./images";
import { KeptWords } from "./keptWords";
import { type LoadPicture, pictureLoader } from "./lastDraft";
import { LikedStories } from "./likedStories";
import { LikeStore, postLikes } from "./likes";
import { NodeChoices } from "./nodeChoices";
import { type Page, PagedList, type PageReader } from "./pagedList";
import { PartDrafts } from "./partDrafts";
import { picturesFor } from "./pictures";
import { ProjectLists } from "./projectLists";
import { QualityChoice } from "./quality";
import { SeenStore } from "./seen";
import { StoryArchive } from "./storyArchive";
import {
  type ProjectToTell,
  type StoryDraft,
  StoryDraftStore,
  unfinishedStory,
} from "./storyDraft";
import { OwnStories, StoryRowStore } from "./storyRow";

/** Who wrote a post of the feed, as far as the app could tell. */
export type Byline =
  | { readonly kind: "profile"; readonly profile: PublicProfile }
  /** An organisation, by its public page. */
  | {
      readonly kind: "organisation";
      readonly id: string;
      readonly name: string;
      /** Or null for one whose name only its members read. */
      readonly website: string | null;
      readonly picture: string | null;
    }
  /** The hub serves neither a profile nor a public page for the account. */
  | { readonly kind: "none" }
  /** The lookup failed, or the post did not verify, so its author is not known. */
  | { readonly kind: "unknown" };

export type FeedEntry = { readonly id: string; readonly post: Post; readonly byline: Byline };

export type AccountStores = {
  /**
   * The following feed. Its owner: nothing else holds the feed's posts. The
   * metadata is up to when the person had seen it as its first page was
   * read, so the mark stays where it is until the next first page.
   */
  readonly feed: PagedList<FeedEntry, SeenUntil>;
  /**
   * The account's own posts, which the profile tab shows. A post that this
   * device published, or may have published, makes it read again.
   */
  readonly ownPosts: PagedList<Post>;
  /**
   * The lists of what an organisation published that are on screen, by its
   * id. Each screen puts its own in and takes it out as it closes.
   */
  readonly voicePosts: Map<string, PagedList<Post>>;
  /** The account's own highlights, which its profile tab shows in a row. */
  readonly highlights: PagedList<Post>;
  /** Makes a highlight of a story. */
  readonly keeper: HighlightKeeper;
  /** Whether this account follows the accounts whose pages are open. */
  readonly followStore: FollowStore;
  /** Whether this account blocks the accounts whose pages are open, and every account it blocks. */
  readonly blockStore: BlockStore;
  /**
   * Whether this account likes the posts its screens show: one entry per
   * post, shared by the feed, the account pages and the own profile.
   */
  readonly likes: LikeStore;
  /**
   * Reads whom this account blocks and which live stories it likes, as the
   * app starts and with the feed's first page. Read beside an unsigned list or
   * story, they would tell the hub who reads it.
   */
  readonly readAhead: () => void;
  /** Whether this account likes the story on screen, answered from what `readAhead` read. */
  readonly storyLikes: LikeStore;
  /** The posts and stories this device showed and has not reported yet. */
  readonly seen: SeenStore;
  /** What a phone keeps of the words not sent, and what the last run did not finish. */
  readonly kept: KeptWords;
  /**
   * What the person wrote in a report and did not send, by what it is about,
   * and in a complaint about one, by the report's id. It speaks of somebody
   * else, so it stays in memory, on a phone too.
   */
  readonly reportDrafts: Map<string, ReportDraft>;
  readonly reportComplaints: Map<string, string>;
  readonly draft: DraftStore;
  /** The drafts for parts of a collaboration that the account writes, and those that an organisation shares. */
  readonly partDrafts: PartDrafts<Draft, DraftStore, PartToDeliver | DraftToShare>;
  readonly partStories: PartDrafts<StoryDraft, StoryDraftStore>;
  /** The stories being written for projects, each under its project and the organisation it is by. */
  readonly projectStories: PartDrafts<StoryDraft, StoryDraftStore, ProjectToTell>;
  /** The story being written, with the signed story kept for "Try again". */
  readonly storyDraft: StoryDraftStore;
  /** The own stories that this device keeps after they end, and the choice whether it does. */
  readonly archive: StoryArchive;
  /** The photos of those stories, read from this device. */
  readonly keptImages: ImageStore;
  /** What the screens say after an action, which one region reads out. */
  readonly announcer: Announcer;
  /** The images of posts, by what their author signed of them: the one owner of their bytes. */
  readonly images: ImageStore;
  /** Brings a picture of a last draft back to its form, by way of `images`. */
  readonly loadPicture: LoadPicture;
  /** From whose own computers the images may come. The account screen takes an answer back. */
  readonly nodes: NodeChoices;
  /** How good photos and videos look on this device. The image store has the same one. */
  readonly quality: QualityChoice;
  /** The followed accounts with a live story, above the feed. */
  readonly storyRow: StoryRowStore;
  /** The own live stories, the first preview of that row. */
  readonly ownStories: OwnStories;
  /** The stories this account opened on this device, which draw the row's ring. */
  readonly opened: OpenedStories;
  /** The statements of reasons about this account's content, each with the content it is about, if the hub still serves it. */
  readonly statements: PagedList<StatementEntry>;
  /** The account's reports with the decision of each. */
  readonly reports: PagedList<ReportEntry>;
  /** The account's notifications. A first page moves the remembered id of `newNotifications`. */
  readonly notifications: PagedList<NotificationEntry>;
  /**
   * The organisations the account is a member of, with its role in each.
   * Leaving one, or lowering the own role, changes it without a read.
   */
  readonly organisations: PagedList<OrganisationEntry>;
  /** The same for projects, also those of each organisation that the account acts for. */
  readonly projects: ProjectLists;
  /** The requests to work together of the account, and of each organisation it acted for. */
  readonly requests: RequestLists;
  /** Whether the hub holds a notification newer than the highest this device showed. */
  readonly newNotifications: NewNotifications;
  /** The same for the list of an organisation the account acts for. */
  readonly newNotificationsOf: (organisation: string) => NewNotifications;
  /** The devices that signed in to the account. */
  readonly devices: PagedList<Device, DeviceList>;
  /** The passkeys that open the account. */
  readonly passkeys: PagedList<Passkey, PasskeyList>;
  /** What became of a replacement of the recovery words. */
  readonly replacement: ReplacementStore;
  /** The way back by mail into this account, while one runs. */
  readonly takeover: TakeoverStore;
  /** What happened to the email address of the account, and not by this device. */
  readonly address: AddressWatch;
  /** Whether the hub wakes this browser. */
  readonly push: PushStore;
  /** The conversations of this device. Nothing loads them before a page that shows them. */
  readonly conversations: ConversationStore;
};

const stores = new WeakMap<AccountApi, AccountStores>();

/** The stores of `api`, made on first use. */
export function storesFor(api: AccountApi): AccountStores {
  const existing = stores.get(api);
  if (existing !== undefined) return existing;
  const opened = new OpenedStories(api.openedStorage());
  const storyRow = new StoryRowStore(
    async () => {
      const answer = await api.readStoryRow();
      if (!answer.ok) return answer;
      const value = answer.value.filter(({ isProject }) => PROJECTS_OFFERED || !isProject);
      // An id that no answer names any more draws no ring: it is forgotten.
      opened.keep(value.map((entry) => entry.newestStoryId));
      return { ok: true, value };
    },
    (entries) =>
      peopleOf(
        api,
        entries.map(({ account }) => account),
        new Map(
          entries.flatMap(({ account, isProject }) => (isProject ? [[account, "project"]] : [])),
        ),
      ),
    opened.getSnapshot,
  );
  const { signal } = new AbortController();
  const ownStories = new OwnStories(() => api.readStories(api.account, signal));
  const feedSeen = api.feedSeenStorage();
  const feed = entryList<SeenUntil>(api, async (cursor) => {
    // Both are read with the feed's first page, and at no other time: a
    // read on coming back from a viewer would tell the hub how long the
    // person looked at an account's stories (principle 3).
    if (cursor === null) {
      void storyRow.read();
      void ownStories.read();
      readAhead();
    }
    const answer = await api.readFeed(cursor);
    if (!answer.ok || cursor !== null) return answer;
    return { ok: true, value: { ...answer.value, meta: feedSeen.read() } };
  });
  const ownPosts = new PagedList<Post>(async (cursor) => {
    const answer = await api.readPosts(cursor);
    return answer.ok
      ? { ok: true, value: { items: answer.value.posts, nextCursor: answer.value.nextCursor } }
      : answer;
  });
  const highlights = highlightList(api, api.account);
  const followStore = new FollowStore(api);
  const blockStore = new BlockStore(api);
  blockStore.onChange((account, on) => {
    if (on) followStore.ended(account);
  });
  followStore.onChange((account, on) => {
    // An unfollowed account's posts and stories leave the feed at once. The
    // posts others put on a page that was unfollowed, and those of a followed
    // account, change with the next walk, which the hub starts on a first
    // page (posts README, "New posts in the feed").
    feed.markStale();
    if (!on) {
      feed.filter((entry) => authorOf(entry.post) !== account);
      storyRow.drop(account);
    }
  });
  const announcer = new Announcer();
  const likes = new LikeStore(postLikes(api), announcer);
  const likedStories = new LikedStories(api);
  const readAhead = () => {
    void blockStore.readAll();
    void likedStories.readAll();
  };
  // A post the hub no longer publishes leaves the lists this tab keeps, as
  // a post deleted from the own profile does.
  likes.onGone((postId) => {
    feed.filter((entry) => entry.id !== postId);
    ownPosts.filter((post) => post.id !== postId);
  });
  const kept = new KeptWords(api.keptWords());
  const draft = new DraftStore(
    api,
    {
      published: () => {
        announcer.say("compose.published");
        // The hub serves the new post first, so the own timeline reads its
        // first page again, if it has read one.
        if (ownPosts.getSnapshot().first.kind !== "idle") void ownPosts.refresh();
      },
      // A send whose answer was lost may have stored the post: the own
      // timeline reads again when it shows next.
      mayHold: () => ownPosts.markStale(),
      say: (message) => announcer.say(message),
    },
    api.pendingStore(),
    platformClock,
    kept,
  );
  const partDrafts = new PartDrafts(
    (to: PartToDeliver | DraftToShare) =>
      new DraftStore(
        api,
        {
          published: (isPost) =>
            announcer.say(
              isPost
                ? "compose.published"
                : "sharedBy" in to
                  ? "sharedDrafts.saved"
                  : "collaborations.draft.submitted",
            ),
          mayHold: () => {},
          say: (message) => announcer.say(message),
        },
        api.pendingStore(),
        platformClock,
        undefined,
        to,
      ),
    (draft: Draft) => {
      if (draft.pending !== "none") return "pending";
      return unfinished(draft) ? "words" : "none";
    },
  );
  const nodes = new NodeChoices(api.account, api.nodeStorage());
  const quality = new QualityChoice(api.qualityStorage());
  const images = new ImageStore(api.readImage, {
    nodes,
    quality,
    relay: api.relayImage,
    preview: api.readPreview,
  });
  const archive = new StoryArchive(api.account, api.archiveStore());
  const keeper = new HighlightKeeper(api, highlights, images, archive, platformClock);
  const storyDraft = new StoryDraftStore(api, announcer, platformClock, kept, archive);
  const storyTo = (to: PartToDeliver | ProjectToTell) =>
    new StoryDraftStore(api, announcer, platformClock, undefined, archive, to);
  const unsentStory = (story: StoryDraft) => (unfinishedStory(story) ? "words" : "none");
  const partStories = new PartDrafts(storyTo, unsentStory);
  const projectStories = new PartDrafts<StoryDraft, StoryDraftStore, ProjectToTell>(
    storyTo,
    unsentStory,
  );
  const markOf = (organisation?: string) =>
    new NewNotifications(api.seenStorage(organisation), async (newerThan) => {
      const answer = await api.readNotifications({ cursor: null, newerThan }, organisation);
      return answer.ok ? { ok: true, value: answer.value.notifications[0]?.id ?? null } : answer;
    });
  const newNotifications = markOf();
  const organisations = new PagedList((cursor) => api.organisations.list(cursor));
  const marks = new Map<string, NewNotifications>();
  const devices = devicesList(api);
  const address = new AddressWatch(api);
  const passkeys = passkeyList(api);
  const made: AccountStores = {
    feed,
    ownPosts,
    voicePosts: new Map(),
    highlights,
    keeper,
    followStore,
    blockStore,
    likes,
    readAhead,
    storyLikes: new LikeStore(likedStories, announcer),
    seen: new SeenStore(api),
    kept,
    reportDrafts: new Map(),
    reportComplaints: new Map(),
    draft,
    partDrafts,
    partStories,
    projectStories,
    storyDraft,
    archive,
    keptImages: keptImages(archive, api.decodeImage),
    announcer,
    images,
    loadPicture: pictureLoader(images, api.decodeImage),
    nodes,
    quality,
    storyRow,
    ownStories,
    opened,
    statements: new PagedList((cursor) => readStatementsPage(api, cursor)),
    reports: new PagedList((cursor) =>
      readReportsPage(api, cursor, (accounts) => bylinesOf(api, accounts)),
    ),
    notifications: new PagedList((cursor) =>
      readNotificationsPage(
        api,
        cursor,
        (accounts) => bylinesOf(api, accounts),
        (id) => newNotifications.shown(id),
      ),
    ),
    organisations,
    projects: new ProjectLists(api, organisations),
    requests: new RequestLists(api),
    newNotifications,
    newNotificationsOf: (organisation) => {
      const mark = marks.get(organisation) ?? markOf(organisation);
      marks.set(organisation, mark);
      return mark;
    },
    devices,
    passkeys,
    replacement: new ReplacementStore(api, async () => {
      await Promise.all([devices.refresh(), passkeys.refresh()]);
    }),
    takeover: new TakeoverStore(api),
    address,
    push: new PushStore(api),
    conversations: new ConversationStore(api, (accounts, known) => bylinesOf(api, accounts, known)),
  };
  let last: DeviceList | undefined;
  devices.subscribe(() => {
    const { first, meta, refreshing } = devices.getSnapshot();
    const own = meta?.devices.find((device) => device.own);
    if (first.kind !== "ready" || refreshing || own?.pausedUntil !== null) return;
    // The hub takes this device's requests, so no refusal of a block still holds.
    unblocked();
    // Once for each list.
    if (meta !== undefined && meta !== last) void address.heard(meta.emailMark);
    last = meta;
    const stories = [storyDraft, ...partStories.all(), ...projectStories.all()];
    for (const held of [draft, ...partDrafts.all(), ...stories]) held.afterRefusal("device_paused");
  });
  stores.set(api, made);
  return made;
}

/**
 * Ends what the stores of `api` hold beyond the page's memory, once the
 * session no longer hands `api` out: after a sign-out, a deletion, or
 * another account. What was seen and not reported is forgotten. The images stop downloading and release their bytes
 * and addresses, the draft stops publishing and frees its photos'
 * copies, the story draft stops its request and drops its text, and the
 * conversations stop their upload and free the chosen photos. The rest is memory the page drops with the stores: the
 * likes hold no download and no address, and a like's answer that arrives
 * after the end lands in a store no screen reads.
 */
export function endStores(api: AccountApi): void {
  const ended = stores.get(api);
  forgetRefused();
  picturesFor(api).end();
  ended?.images.end();
  ended?.keptImages.end();
  ended?.seen.end();
  ended?.draft.end();
  for (const draft of ended?.partDrafts.all() ?? []) draft.end();
  for (const story of ended?.partStories.all() ?? []) story.end();
  for (const story of ended?.projectStories.all() ?? []) story.end();
  ended?.keeper.end();
  ended?.storyDraft.end();
  ended?.conversations.stopKeeping();
  ended?.conversations.close();
  ended?.replacement.close();
  ended?.kept.end();
}

/** The highlights of `account`, which the hub answers all at once. */
export const highlightList = (api: Pick<ReaderApi, "readHighlights">, account: string) =>
  new PagedList<Post>(async () => {
    const answer = await api.readHighlights(account);
    return answer.ok ? { ok: true, value: { items: answer.value, nextCursor: null } } : answer;
  });

export function authorOf(post: Post): string | null {
  return post.kind === "unverified" ? null : post.author;
}

/** How many lookups of public pages run at once for one page. */
export const LOOKUPS_AT_ONCE = 4;

/**
 * A list of posts by many authors, each with the profile of its author. An
 * author the list already shows keeps the profile it has; the others are
 * read once per page, all together. With `blocks` it leaves out the
 * posts of blocked accounts.
 */
export function entryList<M = undefined>(
  api: AccountApi,
  read: (cursor: string | null) => Promise<Outcome<PostsPage & { readonly meta?: M }>>,
  blocks?: BlockStore,
): PagedList<FeedEntry, M> {
  const readPosts: PageReader<Post, M> = async (cursor) => {
    const answer = await read(cursor);
    if (!answer.ok) return answer;
    const { posts, ...page } = answer.value;
    return { ok: true, value: { ...page, items: posts } };
  };
  // Left out before their names are read, so none is read for nothing.
  const readShown = blocks?.leaveOut(authorOf, readPosts) ?? readPosts;
  const list = new PagedList<FeedEntry, M>(async (cursor) => {
    const answer = await readShown(cursor);
    if (!answer.ok) return answer;
    const known = new Map<string, Byline>();
    if (cursor !== null) {
      for (const { post, byline } of list.getSnapshot().items) {
        const author = authorOf(post);
        if (author !== null) known.set(author, byline);
      }
    }
    const { items: posts, ...page } = answer.value;
    const authors = posts.map(authorOf).filter((author) => author !== null);
    const bylines = await bylinesOf(api, authors, known);
    const items = posts.map((post): FeedEntry => {
      const author = authorOf(post);
      const byline = author === null ? undefined : bylines.get(author);
      return { id: post.id, post, byline: byline ?? { kind: "unknown" } };
    });
    return { ok: true, value: { ...page, items } };
  });
  return list;
}

export const entryAuthor = (entry: FeedEntry): string | null => authorOf(entry.post);

/**
 * Takes the items of an account off `list` when this account blocks it. If
 * that leaves nothing of a list with more pages, it reads the list again.
 */
export function useLeaveOut<T extends { readonly id: string }, M>(
  blocks: BlockStore,
  list: PagedList<T, M>,
  authorOf: (item: T) => string | null,
): void {
  useEffect(
    () =>
      blocks.onChange((account, on) => {
        if (!on) return;
        list.filter((item) => authorOf(item) !== account);
        const { items, more } = list.getSnapshot();
        if (items.length === 0 && more.kind !== "end") void list.refresh();
      }),
    [blocks, list, authorOf],
  );
}

/** Who reads what names an account. */
export type NameReader =
  | Pick<AccountApi, "account" | "readProfileOf" | "readProfilesOf" | "organisations">
  | Pick<VisitorApi, "account" | "readProfileOf" | "readProfilesOf">;

/**
 * Reads what names `account`: its profile, or the public page of an
 * organisation, which the hub shows only to people who are signed in. Without
 * `organisations` it does not ask whether the account is one.
 */
export async function readByline(
  api: NameReader,
  account: string,
  organisations = VOICES_OFFERED,
): Promise<Outcome<Byline>> {
  const profile = await api.readProfileOf(account);
  return profile.ok ? bylineWith(api, account, profile.value, organisations) : profile;
}

/** `readByline` once the hub said which `profile` `account` has, if any. */
async function bylineWith(
  api: NameReader,
  account: string,
  profile: PublicProfile | null,
  organisations: boolean,
): Promise<Outcome<Byline>> {
  if (profile !== null) return { ok: true, value: { kind: "profile", profile } };
  if (!organisations || api.account === null) return { ok: true, value: { kind: "none" } };
  const page = await api.organisations.readFound(account);
  if (page.ok) {
    const { name, website, picture = null } = page.value;
    return { ok: true, value: { kind: "organisation", id: account, name, website, picture } };
  }
  return pageRefusal(page.problem) === "not_found" ? { ok: true, value: { kind: "none" } } : page;
}

/**
 * The line that names each of `accounts`: as `known` has it, unless that
 * is `unknown`, or as `readByline` answers, with all profiles in one request.
 */
export async function bylinesOf(
  api: NameReader,
  accounts: readonly string[],
  known: ReadonlyMap<string, Byline> = new Map(),
  organisations = VOICES_OFFERED,
): Promise<Map<string, Byline>> {
  const bylines = new Map([...known].filter(([, byline]) => byline.kind !== "unknown"));
  const missing = [...new Set(accounts.filter((account) => !bylines.has(account)))];
  const profiles = await api.readProfilesOf(missing);
  await inBatches(missing, LOOKUPS_AT_ONCE, async (account) => {
    const profile = profiles.get(account);
    const read =
      profile === undefined ? null : await bylineWith(api, account, profile, organisations);
    bylines.set(account, read?.ok ? read.value : { kind: "unknown" });
  });
  return bylines;
}

/** An account in a list, with what names it. */
export type Person = {
  readonly id: string;
  readonly byline: Byline;
  /** Of an organisation or project: its name, or null when the hub did not give it, and its picture. */
  readonly page?: { readonly kind: PageKind; readonly name: string | null } & Pictured;
};

/** Reads the profile of each account of a page for its row, or the public page of an organisation or project. */
export async function withBylines(
  api: AccountApi,
  { accounts, pages = new Map(), nextCursor }: AccountsPage,
): Promise<Outcome<Page<Person>>> {
  return { ok: true, value: { items: await peopleOf(api, accounts, pages), nextCursor } };
}

/** What names each of `accounts`, of which `pages` says the organisations and projects. */
export async function peopleOf(
  api: AccountApi,
  accounts: readonly string[],
  pages: ReadonlyMap<string, PageKind>,
): Promise<Person[]> {
  const read = new Map<string, PublicWords>();
  const [bylines] = await Promise.all([
    bylinesOf(
      api,
      accounts.filter((account) => !pages.has(account)),
    ),
    inBatches([...pages], LOOKUPS_AT_ONCE, async ([id, kind]) => {
      const answer = await api[`${kind}s`].readPublicPage(id);
      if (answer.ok) read.set(id, answer.value);
    }),
  ]);
  return accounts.map((account): Person => {
    const kind = pages.get(account);
    const { name = null, picture = null } = read.get(account) ?? {};
    return {
      id: account,
      byline: bylines.get(account) ?? { kind: "unknown" },
      ...(kind !== undefined && { page: { kind, name, picture } }),
    };
  });
}

/** Runs `run` for each value, at most `size` at once. */
export async function inBatches<T>(
  values: readonly T[],
  size: number,
  run: (value: T) => Promise<void>,
): Promise<void> {
  // One iterator shared by the workers: each value is taken once.
  const queue = values[Symbol.iterator]();
  const worker = async () => {
    for (let step = queue.next(); step.done !== true; step = queue.next()) {
      await run(step.value);
    }
  };
  await Promise.all(Array.from({ length: Math.min(size, values.length) }, worker));
}

/** Reads a store's snapshot and renders again when it changes. */
export function useSnapshot<S>(store: {
  subscribe: (listener: () => void) => () => void;
  getSnapshot: () => S;
}): S {
  return useSyncExternalStore(store.subscribe, store.getSnapshot, store.getSnapshot);
}
