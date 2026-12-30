import { Panel, PillButton, Text } from "@whitespace/ui";
import { useCallback, useRef } from "react";
import { useIntl } from "react-intl";
import { unseenOf } from "../collaborations/DraftScreen";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { Section } from "../members/Section";
import { ChangeNotice, useChange } from "../members/useChange";
import { useRead, useReadOnReturn } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { postItem } from "../page/lists";
import { SinglePost } from "../page/Timeline";
import { nameOf } from "../people/PeopleList";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome } from "../session/controller";
import { type Problem, pageRefusal } from "../session/problems";
import { type Byline, bylinesOf, storesFor, useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import type { Organisation } from "./api";
import type { SharedDraft, SharedDraftEntry } from "./drafts";
import { organisationDraftFormHref, organisationDraftHref, organisationDraftsHref } from "./routes";
import { edits } from "./voiceMenu";

/** Under which name the tab keeps what the account wrote of the draft `id`, or of a new one. */
const FORMS = "shared/";
export const formsOf = (organisation: string) => `${FORMS}${organisation}/`;
export const formKey = (organisation: string, id: string | null) =>
  `${formsOf(organisation)}${id ?? ""}`;

/** The way to the drafts that the members of an organisation share. */
export function SharedDraftsPart({ id }: { id: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <Section title={intl.formatMessage({ id: "sharedDrafts.title" })}>
      <Text>{intl.formatMessage({ id: "sharedDrafts.what" })}</Text>
      <PillButton
        label={intl.formatMessage({ id: "sharedDrafts.open" })}
        {...linkTo(organisationDraftsHref(id))}
      />
    </Section>
  );
}

/** Who saved the draft last, and when. The hub leaves the name out of somebody who hides or left. */
export function SavedLine({
  draft: { savedBy, savedAt },
  bylines,
}: {
  draft: Pick<SharedDraftEntry, "savedBy" | "savedAt">;
  bylines: ReadonlyMap<string, Byline>;
}) {
  const intl = useIntl();
  const date = intl.formatDate(dateOf(savedAt), { dateStyle: "medium", timeStyle: "short" });
  const byline = savedBy === null ? undefined : bylines.get(savedBy);
  return (
    <Text variant="caption" tone="muted">
      {byline === undefined || byline.kind === "unknown"
        ? intl.formatMessage({ id: "sharedDrafts.savedAt" }, { date })
        : intl.formatMessage(
            { id: "sharedDrafts.savedBy" },
            { date, name: isolate(nameOf(byline, intl)) },
          )}
    </Text>
  );
}

/** What a post made of the draft would show, with what no reader sees and a screen reader uses. */
export function DraftShown({ api, draft }: { api: AccountApi; draft: SharedDraft }) {
  const intl = useIntl();
  const item = postItem(draft.shows, intl);
  return (
    <>
      {(item.kind === "text" || item.kind === "post") && (
        <SinglePost item={item} images={storesFor(api).images} />
      )}
      {unseenOf(draft.shows, intl).map((line) => (
        <Text key={line} variant="caption" tone="muted">
          {line}
        </Text>
      ))}
    </>
  );
}

const named = (api: AccountApi, drafts: readonly Pick<SharedDraftEntry, "savedBy">[]) =>
  bylinesOf(
    api,
    drafts.flatMap(({ savedBy }) => savedBy ?? []),
  );

/** One draft with who saved it, read as the caller of the page sees it. */
export async function readSharedDraft(api: AccountApi, organisation: string, id: string) {
  const [page, draft] = await Promise.all([
    api.organisations.read(organisation),
    api.sharedDrafts.read(organisation, id),
  ]);
  if (!page.ok) return page;
  if (!draft.ok) return draft;
  const bylines = await named(api, [draft.value]);
  return { ok: true, value: { page: page.value, draft: draft.value, bylines } } as const;
}

/** Why nothing shows, with a new try where that can help. */
function Refused({ problem, again }: { problem: Problem; again: () => void }) {
  const intl = useIntl();
  return (
    <ProblemNotice
      problem={problem}
      {...(pageRefusal(problem) === null && {
        action: { label: intl.formatMessage({ id: "common.tryAgain" }), onPress: again },
      })}
    />
  );
}

type Listed = {
  readonly page: Organisation;
  readonly drafts: readonly SharedDraftEntry[];
  readonly bylines: ReadonlyMap<string, Byline>;
};

async function readList(api: AccountApi, organisation: string): Promise<Outcome<Listed>> {
  const [page, drafts] = await Promise.all([
    api.organisations.read(organisation),
    api.sharedDrafts.list(organisation),
  ]);
  if (!page.ok) return page;
  if (!drafts.ok) return drafts;
  const bylines = await named(api, drafts.value);
  return { ok: true, value: { page: page.value, drafts: drafts.value, bylines } };
}

/**
 * The drafts that the members of an organisation share, the one saved last
 * first. What this device holds and the hub does not stands above them, also of
 * a draft that somebody else deleted meanwhile.
 */
export function SharedDraftsScreen({
  api,
  organisation,
}: {
  api: AccountApi;
  organisation: string;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave(`/organisation/${organisation}`);
  const { partDrafts } = storesFor(api);
  useSnapshot(partDrafts);
  const [answer, again] = useRead(
    useCallback(() => readList(api, organisation), [api, organisation]),
  );
  useReadOnReturn(again);
  const forms = formsOf(organisation);
  const unsaved = partDrafts.unsentUnder(forms).map((key) => key.slice(forms.length));
  const words = (text: string) =>
    text === "" ? intl.formatMessage({ id: "sharedDrafts.noText" }) : text;
  const textOf = (id: string) =>
    partDrafts.of(`${forms}${id}`, { sharedBy: organisation }).getSnapshot().text;
  const writes = answer?.ok === true && edits(answer.value.page.role);
  return (
    <ActionScreen
      testID="shared-drafts"
      back={leave}
      {...(writes && {
        actions: (
          <PillButton
            variant="primary"
            label={intl.formatMessage({ id: "sharedDrafts.new" })}
            {...linkTo(organisationDraftFormHref(organisation, null))}
          />
        ),
      })}
    >
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: "sharedDrafts.title" })}
      </Text>
      {answer === null ? (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "sharedDrafts.loading" })}
        </Text>
      ) : !answer.ok ? (
        <Refused problem={answer.problem} again={() => void again()} />
      ) : (
        <>
          <Text>
            {intl.formatMessage(
              { id: "sharedDrafts.who" },
              { name: isolate(answer.value.page.name) },
            )}
          </Text>
          {!writes && <Text>{intl.formatMessage({ id: "sharedDrafts.readsOnly" })}</Text>}
          {writes &&
            unsaved.map((id) => (
              <Panel key={id} gap="sm" testID="unsaved-draft">
                <Text>
                  {intl.formatMessage({
                    id: id === "" ? "sharedDrafts.unsavedNew" : "sharedDrafts.unsaved",
                  })}
                </Text>
                <PillButton
                  label={intl.formatMessage({ id: "sharedDrafts.goOn" })}
                  name={intl.formatMessage(
                    { id: "sharedDrafts.goOnNamed" },
                    { text: isolate(words(textOf(id)).slice(0, 60)) },
                  )}
                  {...linkTo(organisationDraftFormHref(organisation, id === "" ? null : id))}
                />
              </Panel>
            ))}
          {answer.value.drafts.length === 0 && (
            <Text tone="muted">{intl.formatMessage({ id: "sharedDrafts.none" })}</Text>
          )}
          {answer.value.drafts.map((draft) => (
            <Panel key={draft.id} gap="sm" testID="shared-draft">
              <Text>{words(draft.text)}</Text>
              {(draft.photos > 0 || draft.recording !== null || draft.paidPartnership) && (
                <Text variant="caption" tone="muted">
                  {[
                    ...(draft.recording !== null
                      ? [
                          intl.formatMessage(
                            { id: "sharedDrafts.recording" },
                            { medium: draft.recording },
                          ),
                        ]
                      : []),
                    ...(draft.photos > 0
                      ? [
                          intl.formatMessage(
                            { id: "sharedDrafts.photos" },
                            { photos: draft.photos },
                          ),
                        ]
                      : []),
                    ...(draft.paidPartnership
                      ? [intl.formatMessage({ id: "sharedDrafts.advertising" })]
                      : []),
                  ].join(" ")}
                </Text>
              )}
              <SavedLine draft={draft} bylines={answer.value.bylines} />
              <PillButton
                label={intl.formatMessage({ id: "sharedDrafts.read" })}
                name={intl.formatMessage(
                  { id: "sharedDrafts.readNamed" },
                  { text: isolate(words(draft.text).slice(0, 60)) },
                )}
                {...linkTo(organisationDraftHref(organisation, draft.id))}
              />
            </Panel>
          ))}
        </>
      )}
    </ActionScreen>
  );
}

/** One shared draft, whole, for every member. Editors go on from here to its form, or delete it. */
export function SharedDraftScreen({
  api,
  organisation,
  id,
}: {
  api: AccountApi;
  organisation: string;
  id: string;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave(organisationDraftsHref(organisation));
  const { announcer } = storesFor(api);
  const [answer, again] = useRead(
    useCallback(() => readSharedDraft(api, organisation, id), [api, organisation, id]),
  );
  useReadOnReturn(again);
  const change = useChange(() => void again());
  const now = answer?.ok ? answer.value : null;
  // What the question names is this version, so another one closes it.
  const { confirming, ask, cancel, trigger } = useConfirmation(now?.draft.version);
  const last = useRef(now);
  if (now !== null) last.current = now;
  const remove = ({ version }: SharedDraft) =>
    change.run(
      () => api.sharedDrafts.delete(organisation, id, version),
      () => {
        announcer.say("sharedDrafts.deleted");
        leave();
      },
    );
  const saver = now?.draft.savedBy ?? null;
  const byline = saver === null || saver === api.account ? undefined : now?.bylines.get(saver);
  return (
    <ActionScreen
      testID="shared-draft-page"
      back={leave}
      actions={
        <>
          <ChangeNotice change={change} />
          {now !== null &&
            edits(now.page.role) &&
            (confirming ? (
              <Confirm
                question={
                  byline === undefined || byline.kind === "unknown"
                    ? intl.formatMessage({ id: "sharedDrafts.deleteConfirm" })
                    : intl.formatMessage(
                        { id: "sharedDrafts.deleteConfirmOf" },
                        { name: isolate(nameOf(byline, intl)) },
                      )
                }
                confirmLabel={intl.formatMessage({ id: "sharedDrafts.delete" })}
                cancelLabel={intl.formatMessage({ id: "common.cancel" })}
                onConfirm={() => void remove(now.draft)}
                onCancel={cancel}
                busy={change.busy}
              />
            ) : (
              <>
                <PillButton
                  ref={trigger}
                  label={intl.formatMessage({ id: "sharedDrafts.delete" })}
                  onPress={ask}
                />
                <PillButton
                  variant="primary"
                  label={intl.formatMessage({ id: "sharedDrafts.edit" })}
                  {...linkTo(organisationDraftFormHref(organisation, id))}
                />
              </>
            ))}
        </>
      }
    >
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: "sharedDrafts.one" })}
      </Text>
      {answer === null ? (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "sharedDrafts.loading" })}
        </Text>
      ) : !answer.ok ? (
        <Refused problem={answer.problem} again={() => void again()} />
      ) : (
        <>
          <DraftMeans page={answer.value.page} />
          <SavedLine draft={answer.value.draft} bylines={answer.value.bylines} />
          <DraftEnds draft={answer.value.draft} />
          <DraftShown api={api} draft={answer.value.draft} />
        </>
      )}
    </ActionScreen>
  );
}

/** Who reads a shared draft. */
export function DraftMeans({ page }: { page: Pick<Organisation, "name"> }) {
  const intl = useIntl();
  return (
    <Text>{intl.formatMessage({ id: "sharedDrafts.who" }, { name: isolate(page.name) })}</Text>
  );
}

/** Until when the hub keeps it. */
export function DraftEnds({ draft: { endsAt } }: { draft: Pick<SharedDraftEntry, "endsAt"> }) {
  const intl = useIntl();
  return (
    <Text variant="caption" tone="muted">
      {intl.formatMessage(
        { id: "sharedDrafts.ends" },
        { date: intl.formatDate(dateOf(endsAt), { dateStyle: "long" }) },
      )}
    </Text>
  );
}
