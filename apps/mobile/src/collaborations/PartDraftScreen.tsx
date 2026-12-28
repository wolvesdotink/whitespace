import { Text, useTheme } from "@whitespace/ui";
import { useCallback, useMemo } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { ComposeScreen } from "../compose/ComposeScreen";
import { useRead } from "../money/useRead";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { StoryWriter } from "../stories/StoryWriter";
import { ActsFor } from "./ActsFor";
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
function refusalOf({ shown, parts }: PartsShown, at: number): Problem | null {
  const part = parts[at];
  if (shown.removed) return { kind: "collaboration", code: "request_removed" };
  if (part === undefined || !part.isOwn) return { kind: "collaboration", code: "part_not_found" };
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

/** Writes a draft for a part that the account, or `organisation`, delivers: a post or a story. */
export function PartDraftScreen({ api, request, at, organisation }: Props) {
  const intl = useIntl();
  const leave = useLeave(partsPath(request, organisation));
  const [answer, again] = useRead(
    useCallback(() => readParts(api, request, organisation), [api, request, organisation]),
    false,
  );
  const problem = answer?.ok ? refusalOf(answer.value, at) : (answer?.problem ?? null);
  if (answer?.ok && problem === null)
    return <Writer {...{ api, request, at, organisation, leave }} read={answer.value} />;
  return (
    <ActionScreen testID="part-draft" back={leave}>
      <Text variant="title" level={1}>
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
  read: { shown, holds, answerDays, parts },
}: Props & { leave: () => void; read: PartsShown }) {
  const intl = useIntl();
  const theme = useTheme();
  const who = whoOf(shown, intl, "collaborations.terms.nobody");
  const part = parts[at]?.part;
  const payment = parts[at]?.payment ?? null;
  const isPaid = part?.price != null;
  const newest = parts[at]?.drafts[0];
  const [post, story] = useMemo(() => {
    const isPaid = parts[at]?.part.price != null;
    const to = { request, number: holds ?? 0, part: at, organisation, isPaid };
    const key = partKey(request, parts, at);
    const { partDrafts, partStories } = storesFor(api);
    return parts[at]?.part.kind === "story"
      ? [null, partStories.of(key, to)]
      : [partDrafts.of(key, to), null];
  }, [api, request, parts, at, holds, organisation]);
  const other = who(shown.side === "first" ? "second" : "first") ?? "";
  const about = part !== undefined && (
    <>
      {shown.own !== null && <ActsFor name={shown.own} />}
      <View testID="draft-part" style={{ gap: theme.space.md }}>
        <PartWords {...{ part, payment, who }} />
      </View>
      <Text>
        {intl.formatMessage({ id: "collaborations.draft.means" }, { who: other, days: answerDays })}
      </Text>
      {newest !== undefined && isApproved(newest) && (
        <Text>{intl.formatMessage({ id: "collaborations.draft.approvedBefore" })}</Text>
      )}
    </>
  );
  return post === null ? (
    <StoryWriter api={api} part={{ store: story, about, isPaid, leave, organisation }} />
  ) : (
    <ComposeScreen api={api} part={{ store: post, about, isPaid, leave }} />
  );
}
