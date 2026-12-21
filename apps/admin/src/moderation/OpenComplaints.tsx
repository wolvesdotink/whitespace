// The open complaints, below the queue: who complains and when, as a link
// to the case, oldest first as the hub gives them. The hub owns the list;
// this component reads it each time the queue's page shows, so a complaint
// decided meanwhile is gone on the way back. The list holds no text, and
// reading it writes nothing to the staff log.

import type { StaffClient } from "@whitespace/crypto";
import { Notice, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { router } from "expo-router";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useText } from "../i18n";
import { type Refusal, refusalOf } from "../staff/refusal";
import type { ComplaintSummary } from "./complaint";
import { when } from "./words";

type List =
  | { readonly kind: "loading" }
  | { readonly kind: "refused"; readonly refusal: Refusal }
  | {
      readonly kind: "ready";
      readonly complaints: readonly ComplaintSummary[];
      /** The cursor of the next page, or `null` after the last. */
      readonly next: string | null;
      /** The read of the next page: under way, refused, or neither. */
      readonly more: "idle" | "loading" | Refusal;
    };

export function OpenComplaints({ client }: { client: StaffClient }) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const [list, setList] = useState<List>({ kind: "loading" });
  const [attempt, setAttempt] = useState(0);
  // The signal of the read from the first page; a later page goes with it.
  const signal = useRef<AbortSignal | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` starts a new read.
  useEffect(() => {
    const abort = new AbortController();
    signal.current = abort.signal;
    setList({ kind: "loading" });
    void client.complaints(undefined, abort.signal).then((answer) => {
      if (abort.signal.aborted) return;
      setList(
        answer.ok
          ? {
              kind: "ready",
              complaints: answer.data.complaints,
              next: answer.data.next_cursor ?? null,
              more: "idle",
            }
          : { kind: "refused", refusal: refusalOf(answer.error) },
      );
    });
    return () => abort.abort();
  }, [client, attempt]);

  const more = () => {
    const current = signal.current;
    if (list.kind !== "ready" || list.next === null || current === null) return;
    const { complaints, next } = list;
    setList({ ...list, more: "loading" });
    void client.complaints(next, current).then((answer) => {
      if (current.aborted) return;
      setList(
        answer.ok
          ? {
              kind: "ready",
              complaints: [...complaints, ...answer.data.complaints],
              next: answer.data.next_cursor ?? null,
              more: "idle",
            }
          : { kind: "ready", complaints, next, more: refusalOf(answer.error) },
      );
    });
  };

  return (
    <>
      <Text variant="title" level={2}>
        {t("moderation.complaints")}
      </Text>
      {list.kind === "loading" && <Text>{t("loading")}</Text>}
      {list.kind === "refused" && (
        <Notice
          text={t(list.refusal)}
          action={{ label: t("moderation.retry"), onPress: () => setAttempt(attempt + 1) }}
        />
      )}
      {list.kind === "ready" && list.complaints.length === 0 && (
        <Text>{t("moderation.complaints_empty")}</Text>
      )}
      {list.kind === "ready" && list.complaints.length > 0 && (
        <Panel>
          <View role="list" testID="complaints" style={{ gap: theme.space.sm }}>
            {list.complaints.map((complaint) => (
              <View
                key={complaint.complaint_id}
                role="listitem"
                style={{ alignItems: "flex-start" }}
              >
                <PillButton
                  testID={`complaint-${complaint.complaint_id}`}
                  role="link"
                  href={`/moderation/${complaint.case_id}`}
                  onPress={() =>
                    router.navigate({
                      pathname: "/moderation/[caseId]",
                      params: { caseId: complaint.case_id },
                    })
                  }
                  label={t("complaint.from", {
                    party: complaint.party,
                    received: when(intl, complaint.received_at),
                    // The list does not say what the case names.
                    kind: "other",
                  })}
                />
              </View>
            ))}
          </View>
        </Panel>
      )}
      {list.kind === "ready" && list.more !== "idle" && list.more !== "loading" && (
        <Notice text={t(list.more)} />
      )}
      {list.kind === "ready" && list.next !== null && (
        <View style={{ alignItems: "flex-start" }}>
          <PillButton
            label={t("moderation.more_complaints")}
            onPress={more}
            disabled={list.more === "loading"}
          />
        </View>
      )}
    </>
  );
}
