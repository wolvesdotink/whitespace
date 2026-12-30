import { type LinkTarget, Panel, PillButton, Text, TextField } from "@whitespace/ui";
import {
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { languageName } from "../compose/rules";
import { useFormGuard } from "../compose/UnloadGuard";
import { isolate } from "../i18n/isolate";
import type { PostImage } from "../images/read";
import { FormButtons } from "../members/form";
import { type Change, ChangeNotice, useChange, useEntered } from "../members/useChange";
import { useRead, useReadOnReturn } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { SharedDraft } from "../organisations/drafts";
import { postItem } from "../page/lists";
import { SinglePost } from "../page/Timeline";
import { personByline } from "../people/PeopleList";
import { commentsHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { PLAYS } from "../player/media";
import type { Project } from "../projects/api";
import { type AccountApi, constructText, type Outcome } from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { ImageStore } from "../state/images";
import { dateOf } from "../statements/sentences";
import { PREVIEW_HEIGHT, StoryFrame, VIDEO_HEIGHT } from "../stories/StoryFrame";
import { StoryMention } from "../stories/StoryMention";
import { OpenMainKeys } from "../voice/OpenMainKeys";
import { ActsFor, SignersCameBack, SignersGone } from "./ActsFor";
import type { ApprovedDraft, DraftRead, PartDraft } from "./api";
import { DraftState } from "./PartsScreen";
import { isApproved, mayObject, type PartShown, type PartsShown, readParts } from "./parts";
import { objectionHref, partsPath } from "./routes";
import { whoOf } from "./TermsScreen";
import { PartWords } from "./TermsText";
import { isTooLong, LIMITS } from "./termsDraft";

/** A draft with the part it is for. */
type DraftShown = PartsShown & {
  readonly draft: PartsShown["parts"][number]["drafts"][number];
  readonly of: PartsShown["parts"][number];
  /** What it shows, or `null` once it is a live post, which has a page. */
  readonly read: DraftRead | null;
  /** The project that this part takes public, `"unread"` if the app does not know that, or `null`. */
  readonly opens: Opened | "unread" | null;
};

type Opened = Pick<Project, "name" | "partFrom">;

/** The project that goes public once the reader publishes `draft`, the first with a price. */
async function readOpened(
  api: AccountApi,
  { shown }: PartsShown,
  { part, isOwn }: PartShown,
  draft: PartDraft,
  organisation: string | null,
): Promise<DraftShown["opens"]> {
  const { project } = shown;
  if (!isOwn || !isApproved(draft) || part.price === null || project === null) return null;
  const projects = organisation === null ? api.projects : api.projectsOf(organisation);
  const read = await projects.read(project);
  if (!read.ok) return "unread";
  return read.value.publicWithPart ? read.value : null;
}

async function readDraft(
  api: AccountApi,
  request: string,
  id: string,
  organisation: string | null,
): Promise<Outcome<DraftShown>> {
  const answer = await readParts(api, request, organisation);
  if (!answer.ok) return answer;
  const parts = answer.value;
  const of = parts.parts.find(({ drafts }) => drafts.some((one) => one.id === id));
  const draft = of?.drafts.find((one) => one.id === id);
  if (of === undefined || draft === undefined)
    return { ok: false, problem: { kind: "collaboration", code: "draft_not_found" } };
  if (draft.live_at != null && of.part.kind === "post")
    return { ok: true, value: { ...parts, of, draft, read: null, opens: null } };
  const { author } = of;
  const [read, opens] = await Promise.all([
    api.collaborations.of(organisation).readDraft({ request, draft: id, author }),
    readOpened(api, parts, of, draft, organisation),
  ]);
  return read.ok ? { ok: true, value: { ...parts, of, draft, read: read.value, opens } } : read;
}

/** What a draft shows, also one that nobody signed. */
type Shown = ApprovedDraft | SharedDraft["shows"];

/** The photos of a draft, and the pictures of its videos and sounds. */
const photosOf = (draft: Shown): readonly PostImage[] =>
  (draft.kind === "text" ? draft.parts : [draft.content]).flatMap((part) => {
    if (part?.kind === "image") return [part.image];
    const picture =
      part?.kind === "video" || part?.kind === "recording" ? part.recording.picture : null;
    return picture === null || typeof picture === "string" ? [] : [picture];
  });

/** What a draft holds that no reader sees and a screen reader uses: its language and its descriptions. */
export function unseenOf(draft: Shown, intl: IntlShape) {
  const { language } = draft.kind === "text" ? draft : draft.shows;
  const described = photosOf(draft).map(({ altText }) => altText);
  return [
    intl.formatMessage(
      { id: "compose.language" },
      {
        language:
          language === null
            ? intl.formatMessage({ id: "compose.languageNone" })
            : languageName(language, intl.locale),
      },
    ),
    ...described.map((text, at) =>
      intl.formatMessage(
        { id: text === "" ? "collaborations.draft.undescribed" : "collaborations.draft.described" },
        { number: at + 1, text: isolate(text) },
      ),
    ),
  ];
}

type Props = {
  api: AccountApi;
  request: string;
  /** The id of the draft, which is that of the signed post or story. */
  draft: string;
  organisation: string | null;
};

/**
 * One draft of a part, whole, as this device verified it. The other side
 * approves exactly this one or asks for changes, and whoever delivers the part
 * publishes it from here once it is approved.
 */
export function DraftScreen({ api, request, draft: id, organisation }: Props) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave(partsPath(request, organisation));
  const [answer, again] = useRead(
    useCallback(() => readDraft(api, request, id, organisation), [api, request, id, organisation]),
    false,
  );
  useReadOnReturn(again);
  const change = useChange(again);
  const last = useRef<DraftShown>(null);
  // What the person pressed is gone after an answer, so the state of the draft takes the focus.
  const state = useRef<FocusTarget>(null);
  const [answers, setAnswers] = useState(0);
  // Whether the page shows whom a story mentions: `null` until the hub answered the last try.
  const [name, setName] = useState<{ tries: number; isRead: boolean | null }>({
    tries: 0,
    isRead: null,
  });
  useEffect(() => {
    if (answers > 0) focus(state.current);
  }, [answers]);
  if (answer?.ok) last.current = answer.value;
  // Without a line, what the person writes stays on the page.
  const now = answer?.ok ? answer.value : change.failed !== null ? last.current : null;
  const act: Acts["act"] = (send, done) =>
    void change.run(
      async () => {
        const sent = await send();
        if (sent.ok) await again();
        // The hub answers the same if the money of the part is not there.
        const isRefused = !sent.ok && sent.problem.kind === "collaboration";
        const isMoney = isRefused && now?.of.part.price != null;
        return isMoney && sent.problem.code === "draft_not_approved"
          ? { ok: false, problem: { kind: "collaboration", code: "part_money_away" } as const }
          : sent;
      },
      () => {
        done();
        setAnswers((before) => before + 1);
      },
    );
  const page = (children: ReactNode) => (
    <ActionScreen
      testID="request-draft"
      back={leave}
      {...(change.failed !== null && { actions: <ChangeNotice change={change} /> })}
    >
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: "collaborations.draft.title" })}
      </Text>
      {children}
    </ActionScreen>
  );
  if (now === null)
    return page(
      answer === null || answer.ok ? (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "collaborations.draft.loading" })}
        </Text>
      ) : (
        <ProblemNotice
          problem={answer.problem}
          {...(answer.problem.kind !== "collaboration" && {
            action: {
              label: intl.formatMessage({ id: "common.tryAgain" }),
              onPress: () => void again(),
            },
          })}
        />
      ),
    );
  const { shown, of, draft, read, opens } = now;
  const { part, payment, isOwn, drafts, rounds } = of;
  const who = whoOf(shown, intl, "collaborations.terms.nobody");
  const other = who(shown.side === "first" ? "second" : "first") ?? "";
  const isNewest = drafts[0] === draft;
  const isOver = of.money === "returned";
  // The hub takes an answer while the payer's bank asks for the money, but publishes nothing.
  const isDisputed = of.money === "disputed" && draft.live_at == null;
  const byline =
    isOwn || shown.other === null ? undefined : personByline(shown.other, intl, linkTo);
  const story = read?.kind === "story" ? read : null;
  // Not why: one of the reasons is for its author alone.
  const missing = intl.formatMessage({ id: "collaborations.draft.notShown" });
  const item =
    read === null || read.kind === "story"
      ? null
      : postItem(read, intl, { ...(byline !== undefined && { byline }) }, missing);
  // Nobody says yes to what this app cannot show. `Answer` waits for the photos and the name.
  const isUnplayed =
    !PLAYS &&
    (read?.kind === "text"
      ? read.parts.some(({ kind }) => kind === "recording")
      : story?.content?.kind === "video");
  const isWhole =
    !isUnplayed &&
    (read?.kind === "text"
      ? read.parts.every(({ kind }) => kind !== "unsupported")
      : story !== null && story.content !== null);
  // The hub forgot the name with the account, and a story without it is another one.
  const isNameGone = story?.shows.hasMention === true && story.shows.mentioned === null;
  const mentioned = story?.shows.mentioned ?? null;
  const naming = {
    isRead: mentioned === null || mentioned === api.account || name.isRead === true,
    // A new try mounts it again.
    again: name.isRead === false ? () => setName({ tries: name.tries + 1, isRead: null }) : null,
  };
  const acts = { api, request, organisation, change, act, other };
  return page(
    <>
      {shown.own !== null && <ActsFor name={shown.own} />}
      {now.isUnproven && <SignersGone {...{ request, organisation }} read={now} />}
      <SignersCameBack read={now} />
      <Panel testID="draft-part">
        <PartWords {...{ part, payment, who }} />
      </Panel>
      <View ref={state} tabIndex={-1}>
        {isOver ? (
          <Text>{intl.formatMessage({ id: "collaborations.error.partOver" })}</Text>
        ) : (
          <DraftState {...{ draft, isOwn }} who={other} />
        )}
      </View>
      {isDisputed && <Text>{intl.formatMessage({ id: "collaborations.error.partDisputed" })}</Text>}
      {!isNewest && <Text>{intl.formatMessage({ id: "collaborations.draft.older" })}</Text>}
      {item !== null &&
        (item.kind === "text" || item.kind === "post" ? (
          <SinglePost item={item} images={storesFor(api).images} />
        ) : (
          <Text role="alert">{intl.formatMessage({ id: "collaborations.draft.unverified" })}</Text>
        ))}
      {read?.kind === "unverified" && (
        <OpenMainKeys api={api} after={read} only={of.author} means="mainKey.openDraft" />
      )}
      {story !== null && <StoryShown {...{ api, story }} authorPage={byline?.open} />}
      {mentioned !== null && (
        <StoryMention
          key={name.tries}
          api={api}
          account={mentioned}
          onRead={(isRead) => setName((now) => ({ ...now, isRead }))}
        />
      )}
      {mentioned !== null && name.isRead === false && (
        <Text>{intl.formatMessage({ id: "collaborations.draft.nameMissing" })}</Text>
      )}
      {read !== null &&
        read.kind !== "unverified" &&
        unseenOf(read, intl).map((line) => (
          <Text key={line} variant="caption" tone="muted">
            {line}
          </Text>
        ))}
      {isNameGone && draft.live_at == null && (
        <Text>{intl.formatMessage({ id: "collaborations.draft.nameGone" })}</Text>
      )}
      {read !== null && read.kind !== "unverified" && !isWhole && (
        <Text>
          {intl.formatMessage({
            id:
              isUnplayed && !isOwn
                ? "collaborations.draft.notPlayedYet"
                : "collaborations.draft.notWhole",
          })}
        </Text>
      )}
      {read === null && (
        <PillButton
          label={intl.formatMessage({ id: "collaborations.draft.open" })}
          {...linkTo(commentsHref(id, of.author))}
        />
      )}
      {read !== null &&
        draft.live_at == null &&
        isNewest &&
        !isOver &&
        !shown.removed &&
        (isOwn
          ? read.kind !== "unverified" &&
            isApproved(draft) &&
            !now.isUnproven &&
            !isNameGone &&
            !isDisputed && <Publish {...{ ...acts, opens }} draft={read} own={shown.own} />
          : draft.answer == null && (
              <Answer
                {...{ ...acts, id, rounds, naming }}
                object={
                  mayObject(of) && of.key !== null
                    ? linkTo(objectionHref(request, of.key, organisation))
                    : null
                }
                mayApprove={isWhole && !isNameGone && !now.isUnproven}
                again={() => void again()}
                draft={read.kind === "unverified" ? null : read}
              />
            ))}
    </>,
  );
}

type Acts = {
  readonly api: AccountApi;
  readonly request: string;
  readonly organisation: string | null;
  readonly change: Change;
  /** Sends an answer, reads the page again, and then says that it is done. */
  readonly act: (send: () => Promise<Outcome<null>>, done: () => void) => void;
  /** The other side. */
  readonly other: string;
};

/**
 * Loads every one of `photos`, also those of a set that nobody turned to, and
 * says whether the page can show them all. `again` asks for those that failed.
 */
function useAllShown(store: ImageStore, photos: readonly PostImage[]) {
  useEffect(() => {
    const wanted = photos.map((photo) => store.want(photo));
    return () => {
      for (const stop of wanted) stop();
    };
  }, [store, photos]);
  const read = () => {
    const states = photos.map(store.stateOf);
    if (states.every(({ kind }) => kind === "shown")) return "shown";
    return states.some((state) => state.kind === "failed" && state.retry) ? "failed" : "missing";
  };
  const state = useSyncExternalStore(store.subscribe, read, read);
  const again = () => {
    for (const photo of photos) store.retry(photo);
  };
  return { state, again };
}

/**
 * What the other side does with a draft that waits: approve it, or ask for
 * changes. It can ask also for one that this device cannot show, since silence
 * would approve it.
 */
function Answer({
  api,
  request,
  organisation,
  change,
  act,
  other,
  id,
  draft,
  mayApprove,
  again,
  naming,
  rounds,
  object,
}: Acts & {
  id: string;
  /** `null` if this device could not verify it. */
  draft: ApprovedDraft | null;
  /** Whether this app can show all of it, and it can still run. */
  mayApprove: boolean;
  /** Reads the draft again. */
  again: () => void;
  /** Whether the page shows whom it mentions, and asks again where that failed. */
  naming: { readonly isRead: boolean; readonly again: (() => void) | null };
  /** How many more times the terms let somebody ask for changes. */
  rounds: number;
  /** Opens the form that objects to it, or `null` where nobody can. */
  object: ReturnType<ReturnType<typeof useLinkTo>> | null;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation(change.failed);
  const [writing, setWriting] = useState(false);
  const [note, setNote] = useEntered(change, "");
  const { announcer, images } = storesFor(api);
  const photos = useAllShown(
    images,
    useMemo(() => (draft === null ? [] : photosOf(draft)), [draft]),
  );
  const isPlayable = draft?.playable === true;
  const isShown = photos.state === "shown" && naming.isRead && isPlayable;
  const waitsFor = !isPlayable
    ? "collaborations.draft.notPlayed"
    : photos.state !== "shown"
      ? "collaborations.draft.notLoaded"
      : "collaborations.draft.notNamed";
  const side = api.collaborations.of(organisation);
  useFormGuard(writing && note !== "");
  const most = intl.formatMessage({ id: "collaborations.write.tooLong" }, { most: LIMITS.note });
  if (writing)
    return (
      <Panel gap="lg">
        {/* Other terms, which allow no more, can hold by the time the page reads them again. */}
        {rounds > 0 && (
          <Text>
            {intl.formatMessage({ id: "collaborations.draft.roundsLeft" }, { left: rounds - 1 })}
          </Text>
        )}
        <TextField
          testID="draft-note"
          label={intl.formatMessage({ id: "collaborations.draft.note" })}
          value={note}
          onChangeText={setNote}
          multiline
          {...(isTooLong(note, LIMITS.note) ? { error: most } : { hint: most })}
          disabled={change.busy}
        />
        <FormButtons
          label={intl.formatMessage({ id: "collaborations.draft.sendChanges" })}
          send={() =>
            act(
              () => side.askForChanges(request, id, constructText(note)),
              () => announcer.say("collaborations.draft.changesSaid", { who: other }),
            )
          }
          change={change}
          cancel={() => setWriting(false)}
          ready={constructText(note) !== "" && !isTooLong(note, LIMITS.note)}
        />
      </Panel>
    );
  // A read since the question may have found that this device cannot show it.
  if (confirming && mayApprove)
    return (
      <Confirm
        question={intl.formatMessage({ id: "collaborations.draft.approveAsk" }, { who: other })}
        confirmLabel={intl.formatMessage({ id: "collaborations.draft.approve" })}
        cancelLabel={intl.formatMessage({ id: "common.cancel" })}
        onConfirm={() =>
          act(
            () => side.approveDraft(request, id),
            () => announcer.say("collaborations.draft.approveSaid"),
          )
        }
        onCancel={cancel}
        busy={change.busy}
        inScroll
      />
    );
  return (
    <>
      {mayApprove && !isShown && <Text>{intl.formatMessage({ id: waitsFor })}</Text>}
      {mayApprove && (photos.state === "failed" || naming.again !== null || !isPlayable) && (
        <PillButton
          label={intl.formatMessage({ id: "common.tryAgain" })}
          onPress={() => {
            photos.again();
            naming.again?.();
            if (!isPlayable) again();
          }}
        />
      )}
      {mayApprove && isShown && (
        <PillButton
          ref={trigger}
          variant="primary"
          label={intl.formatMessage({ id: "collaborations.draft.approve" })}
          onPress={ask}
          disabled={change.busy}
        />
      )}
      {rounds > 0 ? (
        <PillButton
          label={intl.formatMessage({ id: "collaborations.draft.askChanges" })}
          onPress={() => setWriting(true)}
          disabled={change.busy}
        />
      ) : (
        <Text>{intl.formatMessage({ id: "collaborations.error.noRounds" })}</Text>
      )}
      {object !== null && (
        <>
          <Text>{intl.formatMessage({ id: "collaborations.objection.toDraft" })}</Text>
          <PillButton
            label={intl.formatMessage({ id: "collaborations.objection.object" }, { of: "part" })}
            {...object}
          />
        </>
      )}
    </>
  );
}

/** A draft of a story, in the frame in which it runs, with all of its words below. */
function StoryShown({
  api,
  authorPage,
  story: { content, shows },
}: {
  api: AccountApi;
  authorPage: LinkTarget | undefined;
  story: Extract<DraftRead, { kind: "story" }>;
}) {
  const intl = useIntl();
  if (content === null) return null;
  const caption = intl.formatMessage({ id: "collaborations.draft.title" });
  return (
    <>
      <View style={{ height: content.kind === "video" ? VIDEO_HEIGHT : PREVIEW_HEIGHT }}>
        <StoryFrame
          {...{ content, caption }}
          label={caption}
          marks={shows}
          authorPage={authorPage}
          store={storesFor(api).images}
          testID="draft-story"
        />
      </View>
      {content.kind !== "text" && content.words !== null && (
        // The frame shortens long ones, and hides them where the picture failed.
        <View testID="draft-words">
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "collaborations.draft.words" })}
          </Text>
          <Text>{content.words.text}</Text>
        </View>
      )}
    </>
  );
}

/** That the project goes public for good with this part, and when. */
function openingOf(opens: Opened | "unread", intl: IntlShape): string {
  if (opens === "unread") return intl.formatMessage({ id: "collaborations.draft.opensMaybe" });
  const name = isolate(opens.name);
  return opens.partFrom === null
    ? intl.formatMessage({ id: "collaborations.draft.opens" }, { name })
    : intl.formatMessage(
        { id: "collaborations.draft.opensFrom" },
        { name, date: dateOf(opens.partFrom) },
      );
}

/** Publishes the approved draft, once the person said so. */
function Publish({
  api,
  request,
  organisation,
  change,
  act,
  draft,
  opens,
  own,
}: Acts & {
  draft: ApprovedDraft;
  opens: DraftShown["opens"];
  /** The name of the organisation on whose page it shows, if it is one's. */
  own: string | null;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation(change.failed);
  const asked = draft.kind === "story" ? "collaborations.draft.publishAskStory" : null;
  const question =
    own === null
      ? intl.formatMessage({ id: asked ?? "collaborations.draft.publishAsk" })
      : intl.formatMessage(
          { id: asked ?? "collaborations.draft.publishAskFor" },
          { organisation: isolate(own) },
        );
  return confirming ? (
    <Confirm
      question={opens === null ? question : `${question} ${openingOf(opens, intl)}`}
      confirmLabel={intl.formatMessage({ id: "collaborations.draft.publish" })}
      cancelLabel={intl.formatMessage({ id: "common.cancel" })}
      onConfirm={() =>
        act(
          () => api.collaborations.of(organisation).publishDraft(request, draft),
          () =>
            storesFor(api).announcer.say(
              draft.kind === "story" ? "storyWriter.published" : "compose.published",
            ),
        )
      }
      onCancel={cancel}
      busy={change.busy}
      inScroll
    />
  ) : (
    <PillButton
      ref={trigger}
      variant="primary"
      label={intl.formatMessage({ id: "collaborations.draft.publish" })}
      onPress={ask}
      disabled={change.busy}
    />
  );
}
