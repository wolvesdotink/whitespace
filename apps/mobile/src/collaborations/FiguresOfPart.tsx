import { PillButton, Text, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { dateOf } from "../statements/sentences";
import type { PartShown } from "./parts";

/**
 * The likes and views of a part that is public, for its two sides: what the hub
 * counted and signed, or when it will. Whoever delivered a post shares them from
 * here if the terms do not.
 */
export function FiguresOfPart({
  api,
  request,
  organisation,
  shown,
  other,
  isOver,
  again,
}: {
  api: AccountApi;
  request: string;
  organisation: string | null;
  shown: PartShown;
  /** What names the other side. */
  other: string;
  /** Whether nobody can share anything any more: a moderator removed the request, the other side is gone, or only the hub says that the own side signed. */
  isOver: boolean;
  /** Reads the page again. */
  again: () => Promise<unknown>;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [sharing, setSharing] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [here] = useState(() => new AbortController());
  useEffect(() => () => here.abort(), [here]);
  const state = useRef<FocusTarget>(null);
  const { part, isOwn, drafts, figures } = shown;
  const [draft] = drafts;
  const { figures_at: at = null, figures_due: due = null } = draft ?? {};
  const mayShare = isOwn && part.kind === "post" && at === null && due === null && !isOver;
  // Both sides can agree on other terms while the question is open. It closes then.
  const { confirming, ask, cancel, close, trigger } = useConfirmation(mayShare);
  if (draft?.live_at == null || (at === null && due === null && !mayShare)) return null;
  const share = async () => {
    setSharing(true);
    setProblem(null);
    const sent = await api.collaborations.of(organisation).shareFigures(request, draft.id);
    // The hub refuses what changed since the page was read.
    if (!here.signal.aborted) await again();
    if (here.signal.aborted) return;
    setProblem(sent.ok ? null : sent.problem);
    setSharing(false);
    close();
    focus(state.current);
  };
  return (
    <View ref={state} tabIndex={-1} testID="part-figures" style={{ gap: theme.space.sm }}>
      {figures !== null && figures !== "unverified" ? (
        <>
          <Text>
            {intl.formatMessage(
              { id: "collaborations.figures.ofPart" },
              { likes: figures.likes, views: figures.views },
            )}
          </Text>
          <Text variant="caption" tone="muted">
            {intl.formatMessage(
              { id: "collaborations.figures.signed" },
              { date: dateOf(figures.takenAt) },
            )}
          </Text>
        </>
      ) : at !== null ? (
        <Text>
          {figures === "unverified"
            ? intl.formatMessage({ id: "collaborations.figures.unverified" })
            : intl.formatMessage({ id: "collaborations.figures.unsigned" }, { date: dateOf(at) })}
        </Text>
      ) : (
        due !== null && (
          <Text>
            {intl.formatMessage(
              { id: "collaborations.figures.due" },
              { kind: part.kind, date: dateOf(due) },
            )}
          </Text>
        )
      )}
      {/* The hub may have taken them although its answer was lost. */}
      {problem !== null && at === null && <ProblemNotice problem={problem} />}
      {mayShare &&
        (confirming ? (
          <Confirm
            question={intl.formatMessage({ id: "collaborations.figures.shareAsk" }, { who: other })}
            confirmLabel={intl.formatMessage({ id: "collaborations.figures.share" })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={() => void share()}
            onCancel={cancel}
            busy={sharing}
            inScroll
          />
        ) : (
          <PillButton
            ref={trigger}
            label={intl.formatMessage({ id: "collaborations.figures.share" })}
            onPress={ask}
          />
        ))}
    </View>
  );
}
