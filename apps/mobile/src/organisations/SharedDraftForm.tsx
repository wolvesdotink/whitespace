import { PillButton, Text, useTheme } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { ComposeScreen } from "../compose/ComposeScreen";
import { useFormGuard } from "../compose/UnloadGuard";
import { readSpeaker, type Speaker } from "../compose/voices";
import { useRead } from "../money/useRead";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome } from "../session/controller";
import { messageOf, pageRefusal } from "../session/problems";
import { type Byline, bylinesOf, storesFor, useSnapshot } from "../state/accountStores";
import { type Draft, type DraftPhoto, type DraftStore, filesOf } from "../state/draft";
import type { DraftRecording } from "../state/recording";
import type { Organisation } from "./api";
import { CopyButton } from "./CopyButton";
import type { SharedDraft } from "./drafts";
import { organisationDraftHref, organisationDraftsHref } from "./routes";
import { DraftEnds, DraftMeans, DraftShown, formKey, SavedLine } from "./SharedDraftsScreen";
import { edits } from "./voiceMenu";

type Props = {
  api: AccountApi;
  organisation: string /** `null` for a new one. */;
  id: string | null;
};

type Read = {
  readonly page: Organisation;
  /** Whether the account can post it as the organisation, or why not. */
  readonly speaker: Outcome<Speaker>;
  /** Whether this device can sign a list of files for the organisation. */
  readonly signs: boolean;
  /** What the hub holds: `null` for a new draft, `"gone"` where it has none. */
  readonly draft: SharedDraft | "gone" | null;
  readonly bylines: ReadonlyMap<string, Byline>;
};

const formOf = (api: AccountApi, { organisation, id }: Omit<Props, "api">): DraftStore =>
  storesFor(api).partDrafts.of(formKey(organisation, id), { sharedBy: organisation });

/** Refusals after which the hub holds something else than the form began with. */
const MOVED: readonly ReturnType<typeof pageRefusal>[] = [
  "draft_changed",
  "draft_not_found",
  "draft_photos_missing",
];

/**
 * Reads the draft, and fills the form with it unless the form holds something
 * that the hub does not have.
 */
async function readForm(api: AccountApi, of: Omit<Props, "api">): Promise<Outcome<Read>> {
  const { organisation, id } = of;
  const page = await api.organisations.read(organisation);
  if (!page.ok) return page;
  if (!edits(page.value.role))
    return { ok: false, problem: { kind: "organisation", code: "forbidden" } };
  const store = formOf(api, of);
  // A form with words can hold another draft than the address names. Of one that this device never
  // saw saved the hub has a version if the answer to the first save was lost.
  const isBlank = store.beginsWith("");
  const held = isBlank ? id : store.shared.id;
  const [speaker, keys, answer] = await Promise.all([
    readSpeaker(api, organisation),
    api.voice.read(organisation),
    held === null ? null : api.sharedDrafts.read(organisation, held),
  ]);
  const isGone = answer?.ok === false && pageRefusal(answer.problem) === "draft_not_found";
  // Without words of the person's there is nothing to keep.
  if (answer?.ok === false && (!isGone || isBlank)) return answer;
  const draft = answer === null ? null : answer.ok ? answer.value : "gone";
  const { loadPicture } = storesFor(api);
  if (draft === null && store.beginsWith("")) store.renew();
  else if (draft !== null && draft !== "gone" && store.beginsWith(draft.shows.id))
    void store.take(draft, loadPicture);
  store.speaksAs(speaker.ok ? speaker.value : null);
  const savedBy = draft === null || draft === "gone" ? null : draft.savedBy;
  const bylines = await bylinesOf(api, savedBy === null ? [] : [savedBy]);
  const signs = keys.ok && keys.value.held.includes("voice");
  return { ok: true, value: { page: page.value, speaker, signs, draft, bylines } };
}

/** Writes a shared draft, for editors, admins and owners. */
export function SharedDraftForm({ api, organisation, id }: Props) {
  const intl = useIntl();
  const leave = useLeave(organisationDraftsHref(organisation));
  const [answer, again] = useRead(
    useCallback(() => readForm(api, { organisation, id }), [api, organisation, id]),
    false,
  );
  // A later read that fails leaves the form and what it holds.
  const last = useRef<Read>(null);
  if (answer?.ok) last.current = answer.value;
  const read = last.current;
  if (read !== null) return <Writer {...{ api, organisation, id, read, leave, again }} />;
  return (
    <ActionScreen testID="shared-draft-form" back={leave}>
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: "sharedDrafts.write" })}
      </Text>
      {answer === null || answer.ok ? (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "sharedDrafts.loading" })}
        </Text>
      ) : (
        <ProblemNotice
          problem={answer.problem}
          {...(pageRefusal(answer.problem) === null && {
            action: {
              label: intl.formatMessage({ id: "common.tryAgain" }),
              onPress: () => void again(),
            },
          })}
        />
      )}
    </ActionScreen>
  );
}

function Writer({
  api,
  organisation,
  id,
  read,
  again,
  leave,
}: Props & { read: Read; again: () => Promise<unknown>; leave: () => void }) {
  const { page, speaker, draft } = read;
  const intl = useIntl();
  const router = useRouter();
  const store = useMemo(() => formOf(api, { organisation, id }), [api, organisation, id]);
  const { publishing, text, photos, recording } = useSnapshot(store);
  const { version } = store.shared;
  const problem =
    publishing.kind === "open" && publishing.problem?.at === "screen"
      ? publishing.problem.problem
      : null;
  // Each refusal is an object of its own, so the same one twice reads twice.
  useEffect(() => {
    if (problem !== null && MOVED.includes(pageRefusal(problem))) void again();
  }, [problem, again]);
  const isGone = draft === "gone" && version !== null;
  // A save under way decides by itself whether another version stands.
  const isOpen = publishing.kind === "open" || publishing.kind === "published";
  const theirs =
    isOpen && draft !== null && draft !== "gone" && draft.version > (version ?? 0) ? draft : null;
  /** The text that did not stay, until the person leaves the page. */
  const [left, setLeft] = useState<{ readonly isOwn: boolean; readonly text: string } | null>(null);
  const [copied, setCopied] = useState(false);
  useFormGuard(left !== null && !copied);
  const said = useRef<FocusTarget>(null);
  const settle = (next: typeof left) => {
    setCopied(false);
    setLeft(next?.text === "" ? null : next);
    // The button that the person pressed is gone.
    focus(said.current);
  };
  const about = (
    <>
      <View ref={said} tabIndex={-1}>
        <DraftMeans page={page} />
      </View>
      {draft !== null && draft !== "gone" && theirs === null && draft.version === version && (
        <>
          <SavedLine draft={draft} bylines={read.bylines} />
          <DraftEnds draft={draft} />
        </>
      )}
      {!speaker.ok && (
        <Text testID="cannot-post" variant="caption" tone="muted">
          {intl.formatMessage({ id: "sharedDrafts.cannotPost" })}{" "}
          {intl.formatMessage(messageOf(speaker.problem))}
        </Text>
      )}
      {isGone && (
        <Framed testID="draft-gone">
          <Text role="alert">{intl.formatMessage({ id: "sharedDrafts.gone" })}</Text>
          <PillButton
            label={intl.formatMessage({ id: "sharedDrafts.asNew" })}
            onPress={() => {
              store.asNew();
              settle(left);
            }}
          />
        </Framed>
      )}
      {theirs !== null && (
        <Theirs
          key={theirs.version}
          {...{ api, theirs }}
          // Of the own form only the text can stay on the page.
          losesFiles={losesFiles({ photos, recording }, theirs)}
          bylines={read.bylines}
          onTake={() => {
            void store.take(theirs, storesFor(api).loadPicture);
            settle({ isOwn: true, text });
          }}
          onKeep={() => {
            store.keepMine(theirs.version);
            settle({ isOwn: false, text: textOf(theirs) });
          }}
        />
      )}
      {left !== null && (
        <Framed testID="draft-left">
          <Text>
            {intl.formatMessage({
              id: left.isOwn ? "sharedDrafts.ownLeft" : "sharedDrafts.theirsLeft",
            })}
          </Text>
          <Text selectable>{left.text}</Text>
          <CopyButton
            text={left.text}
            copy="sharedDrafts.copy"
            share="sharedDrafts.share"
            onDone={() => setCopied(true)}
          />
        </Framed>
      )}
    </>
  );
  return (
    <ComposeScreen
      api={api}
      shared={{
        store,
        about,
        waits: isGone || theirs !== null,
        signs: read.signs,
        leave,
        // The text that did not stay is on this page alone, so the person leaves it.
        saved: () => {
          if (left !== null) return;
          if (store.shared.id === id && router.canGoBack()) router.back();
          else router.replace(organisationDraftHref(organisation, store.shared.id));
        },
      }}
    />
  );
}

/** A part of the form that stands apart from what the person writes. A panel in a panel does not show. */
function Framed({ testID, children }: { testID: string; children: ReactNode }) {
  const theme = useTheme();
  return (
    <View
      testID={testID}
      style={{
        gap: theme.space.md,
        padding: theme.space.lg,
        borderRadius: theme.radius.panel,
        borderWidth: theme.borderWidth.thin,
        borderColor: theme.colors.panelHairline,
      }}
    >
      {children}
    </View>
  );
}

/** Whether what the form holds beside its text is not in `theirs`. */
function losesFiles(
  { photos, recording }: Pick<Draft, "photos" | "recording">,
  theirs: SharedDraft,
) {
  const { parts } = theirs.shows;
  const hasPhoto = ({ copy, altText }: DraftPhoto) =>
    parts.some(
      (part) =>
        part.kind === "image" &&
        copy.kind === "ready" &&
        filesOf(copy).some((file) => file === part.image.original) &&
        part.image.altText === altText,
    );
  const hasRecording = ({ copy, words, cover }: DraftRecording) =>
    parts.some((part) => {
      if (part.kind !== "recording" || copy.kind !== "ready") return false;
      const { original, medium, title, altText, picture } = part.recording;
      if (original !== copy.contentId) return false;
      const isVideo = medium === "video";
      const beside = isVideo ? copy.poster : cover;
      const shown = typeof picture === "string" ? null : picture;
      return (
        (shown?.original ?? null) === (beside?.contentId ?? null) &&
        (isVideo ? altText === words : title === words && altText === (cover?.altText ?? ""))
      );
    });
  return !photos.every(hasPhoto) || (recording !== null && !hasRecording(recording));
}

const textOf = ({ shows }: SharedDraft) =>
  shows.parts.flatMap((part) => (part.kind === "text" ? part.text : [])).join("\n\n");

/** What another member saved after the form began, and which of both stays. */
function Theirs({
  api,
  theirs,
  losesFiles,
  bylines,
  onTake,
  onKeep,
}: {
  api: AccountApi;
  theirs: SharedDraft;
  losesFiles: boolean;
  bylines: ReadonlyMap<string, Byline>;
  onTake: () => void;
  onKeep: () => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const keep = useConfirmation();
  const take = useConfirmation();
  const asks = keep.confirming ? keep : take.confirming ? take : null;
  return (
    <Framed testID="draft-theirs">
      <Text role="alert">
        {intl.formatMessage({
          id: theirs.savedBy === api.account ? "sharedDrafts.changedOwn" : "sharedDrafts.changed",
        })}
      </Text>
      <SavedLine draft={theirs} bylines={bylines} />
      <DraftShown api={api} draft={theirs} />
      {asks !== null ? (
        <Confirm
          inScroll
          question={intl.formatMessage({
            id: asks === keep ? "sharedDrafts.keepConfirm" : "sharedDrafts.takeConfirm",
          })}
          confirmLabel={intl.formatMessage({
            id: asks === keep ? "sharedDrafts.keepMine" : "sharedDrafts.takeTheirs",
          })}
          cancelLabel={intl.formatMessage({ id: "common.cancel" })}
          onConfirm={asks === keep ? onKeep : onTake}
          onCancel={asks.cancel}
        />
      ) : (
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
          <PillButton
            ref={keep.trigger}
            label={intl.formatMessage({ id: "sharedDrafts.keepMine" })}
            onPress={keep.ask}
          />
          <PillButton
            ref={take.trigger}
            label={intl.formatMessage({ id: "sharedDrafts.takeTheirs" })}
            onPress={losesFiles ? take.ask : onTake}
          />
        </View>
      )}
    </Framed>
  );
}
