import { Text, useTheme } from "@whitespace/ui";
import { useCallback, useMemo } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { ComposeScreen } from "../compose/ComposeScreen";
import { isolate } from "../i18n/isolate";
import { useRead } from "../money/useRead";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { mentionOf } from "../stories/MentionField";
import { StoryWriter } from "../stories/StoryWriter";
import { ActsFor, SignersCameBack } from "./ActsFor";
import { isApproved, isLate, type PartsShown, partKey, readParts } from "./parts";
import { partsPath } from "./routes";
import { whoOf } from "./TermsScreen";
import { PartWords } from "./TermsText";

type Props = {
  api: AccountApi;
  request: string;
  /** The place of the part in the terms that hold, from 0. */
  at: number;
  organisation: string | null;
};

/** Why nobody writes a draft of the part at `at` now, in the words of the hub, or `null`. */
function refusalOf({ shown, parts, isUnproven }: PartsShown, at: number): Problem | null {
  const part = parts[at];
  if (shown.removed) return { kind: "collaboration", code: "request_removed" };
  if (part === undefined || !part.isOwn) return { kind: "collaboration", code: "part_not_found" };
  if (isUnproven) return { kind: "collaboration", code: "terms_unproven" };
  if (part.money === "not_paid") return { kind: "collaboration", code: "part_not_paid" };
  if (part.money === "disputed") return { kind: "collaboration", code: "part_disputed" };
  if (part.money === "objected") return { kind: "collaboration", code: "part_objected" };
  if (part.money === "returned") return { kind: "collaboration", code: "part_over" };
  if (part.money === "released") return { kind: "collaboration", code: "part_done" };
  if (part.money === "paid" && isLate(part))
    return { kind: "collaboration", code: "last_day_passed" };
  const [newest] = part.drafts;
  if (newest === undefined) return null;
  if (newest.live_at != null) return { kind: "collaboration", code: "part_live" };
  return newest.answer == null ? { kind: "collaboration", code: "draft_waits" } : null;
}

/** The form for the part at `at`, which this tab keeps in every version of the terms. */
function formOf(
  api: AccountApi,
  { parts, holds }: PartsShown,
  { request, at, organisation }: Pick<Props, "request" | "at" | "organisation">,
) {
  const part = parts[at]?.part;
  const to = { request, number: holds ?? 0, part: at, organisation, isPaid: part?.price != null };
  const key = partKey(request, parts, at);
  const { partDrafts, partStories } = storesFor(api);
  return part?.kind === "story"
    ? ({ kind: "story", store: partStories.of(key, to) } as const)
    : ({ kind: "text", store: partDrafts.of(key, to) } as const);
}

/**
 * Reads where the part stands, and fills the form with its last draft unless
 * the person wrote something in it. Of a draft that ended, that the hub
 * withholds or that does not verify the form takes nothing. `begun` says that
 * it took one.
 */
async function readForm(
  api: AccountApi,
  of: Pick<Props, "request" | "at" | "organisation">,
): Promise<Outcome<PartsShown & { readonly begun: boolean }>> {
  const { request, at, organisation } = of;
  const answer = await readParts(api, request, organisation);
  if (!answer.ok) return answer;
  const empty = { ok: true, value: { ...answer.value, begun: false } } as const;
  const { author, drafts: [newest] = [] } = answer.value.parts[at] ?? {};
  if (author === undefined || newest === undefined) return empty;
  if (refusalOf(answer.value, at) !== null) return empty;
  const form = formOf(api, answer.value, of);
  if (!form.store.beginsWith(newest.id)) return empty;
  const last = await api.collaborations
    .of(organisation)
    .readDraft({ request, draft: newest.id, author });
  if (!last.ok) return last.problem.kind === "unreachable" ? last : empty;
  const { value } = last;
  const { loadPicture: load } = storesFor(api);
  const whom = value.kind === "story" ? value.shows.mentioned : null;
  const read = whom === null ? null : await api.readProfileOf(whom);
  // The person may have written something while the draft was read.
  if (!form.store.beginsWith(newest.id)) return empty;
  if (form.kind === "text" && value.kind === "text") void form.store.begin(value, load);
  else if (form.kind === "story" && value.kind === "story" && value.content !== null) {
    void form.store.begin(value, read?.ok && read.value ? mentionOf(read.value) : null, load);
  } else return empty;
  return { ok: true, value: { ...answer.value, begun: true } };
}

/** Writes a draft for a part that the account, or `organisation`, delivers: a post or a story. */
export function PartDraftScreen({ api, request, at, organisation }: Props) {
  const intl = useIntl();
  const leave = useLeave(partsPath(request, organisation));
  const [answer, again] = useRead(
    useCallback(
      () => readForm(api, { request, at, organisation }),
      [api, request, at, organisation],
    ),
    false,
  );
  const problem = answer?.ok ? refusalOf(answer.value, at) : (answer?.problem ?? null);
  if (answer?.ok && problem === null)
    return <Writer {...{ api, request, at, organisation, leave }} read={answer.value} />;
  return (
    <ActionScreen testID="part-draft" back={leave}>
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: "collaborations.draft.title" })}
      </Text>
      {problem === null ? (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "collaborations.parts.loading" })}
        </Text>
      ) : (
        <ProblemNotice
          problem={problem}
          {...(answer?.ok === false && {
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
  request,
  at,
  organisation,
  leave,
  read,
}: Props & { leave: () => void; read: PartsShown & { readonly begun: boolean } }) {
  const { shown, answerDays, parts, begun } = read;
  const intl = useIntl();
  const theme = useTheme();
  const who = whoOf(shown, intl, "collaborations.terms.nobody");
  const part = parts[at]?.part;
  const payment = parts[at]?.payment ?? null;
  const isPaid = part?.price != null;
  const newest = parts[at]?.drafts[0];
  const form = useMemo(
    () => formOf(api, read, { request, at, organisation }),
    [api, read, request, at, organisation],
  );
  const other = who(shown.side === "first" ? "second" : "first") ?? "";
  const about = part !== undefined && (
    <>
      {shown.own !== null && <ActsFor name={shown.own} />}
      <SignersCameBack read={read} />
      <View testID="draft-part" style={{ gap: theme.space.md }}>
        <PartWords {...{ part, payment, who }} />
      </View>
      <Text>
        {intl.formatMessage({ id: "collaborations.draft.means" }, { who: other, days: answerDays })}
      </Text>
      {newest !== undefined && isApproved(newest) && (
        <Text>{intl.formatMessage({ id: "collaborations.draft.approvedBefore" })}</Text>
      )}
      {begun && shown.own !== null && (
        // One key signs for all of its editors, so nobody can tell who sent it.
        <Text>
          {intl.formatMessage(
            { id: "collaborations.draft.fromOthers" },
            { organisation: isolate(shown.own) },
          )}
        </Text>
      )}
    </>
  );
  return form.kind === "story" ? (
    <StoryWriter api={api} part={{ store: form.store, about, isPaid, leave, organisation }} />
  ) : (
    <ComposeScreen api={api} part={{ store: form.store, about, isPaid, leave }} />
  );
}
