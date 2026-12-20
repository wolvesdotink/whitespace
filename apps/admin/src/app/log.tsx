// The staff log, newest first, as the hub answers `GET /staff/log`. The
// screen's state is the one owner of what it shows: the pages read so far
// and the head hash of the first, which go with the screen and reach no
// storage. Every string of an entry is shown as text.

import type { StaffClient } from "@whitespace/crypto";
import { Notice, Panel, PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { entrySentence, type LogEntry, logTime, olderThan } from "../log/words";
import { Heading } from "../screens/Heading";
import { type Refusal, refusalOf } from "../staff/refusal";
import { sectionsFor } from "../staff/sections";

type Log =
  | { readonly kind: "loading" }
  | { readonly kind: "refused"; readonly refusal: Refusal }
  | {
      readonly kind: "ready";
      /** The hash of the newest entry when the first page was read. */
      readonly head: string | null;
      readonly entries: readonly LogEntry[];
      /** The `before` of the next older page, or `null` once the first entry shows. */
      readonly next: number | null;
      /** The read of the next older page: under way, refused, or neither. */
      readonly more: "idle" | "loading" | Refusal;
    };

/** The Staff log section, for a member whose permissions include `read_staff_log`. */
export default function StaffLog() {
  const t = useText();
  const { step } = useDevice();
  if (step.kind !== "signed_in") return null;
  const allowed = sectionsFor(step.me.permissions).some((section) => section.href === "/log");
  return (
    <>
      <Heading>{t("log.title")}</Heading>
      {allowed ? <Entries client={step.client} /> : <Text>{t("log.not_in_role")}</Text>}
    </>
  );
}

/**
 * The entries carry ids only, as text, and link nowhere: opening a case
 * from here would write `case_read` under the reader's staff id.
 */
function Entries({ client }: { client: StaffClient }) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const [log, setLog] = useState<Log>({ kind: "loading" });
  const [attempt, setAttempt] = useState(0);
  const end = useRef<ComponentRef<typeof View>>(null);
  // Set when an older page reaches the first entry, so focus moves from the
  // button that goes to the sentence that ends the log.
  const [focusEnd, setFocusEnd] = useState(false);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` starts a new read.
  useEffect(() => {
    const abort = new AbortController();
    setLog({ kind: "loading" });
    void client.log(undefined, abort.signal).then((answer) => {
      if (abort.signal.aborted) return;
      setLog(
        answer.ok
          ? {
              kind: "ready",
              head: answer.data.head ?? null,
              entries: answer.data.entries,
              next: olderThan(answer.data.entries),
              more: "idle",
            }
          : { kind: "refused", refusal: refusalOf(answer.error) },
      );
    });
    return () => abort.abort();
  }, [client, attempt]);
  useEffect(() => {
    if (focusEnd) webElement(end.current)?.focus();
  }, [focusEnd]);

  if (log.kind === "loading") return <Text>{t("loading")}</Text>;
  if (log.kind === "refused") {
    return (
      <Notice
        text={t(log.refusal)}
        action={{ label: t("log.retry"), onPress: () => setAttempt(attempt + 1) }}
      />
    );
  }
  const { head, entries, next, more } = log;
  const older = () => {
    if (next === null || more === "loading") return;
    setLog({ ...log, more: "loading" });
    void client.log(next).then((answer) => {
      if (!answer.ok) {
        setLog({ ...log, more: refusalOf(answer.error) });
        return;
      }
      const page = answer.data.entries;
      const after = olderThan(page);
      setLog({ ...log, entries: [...entries, ...page], next: after, more: "idle" });
      if (after === null) setFocusEnd(true);
    });
  };
  return (
    <>
      {head !== null && <Head hash={head} />}
      {entries.length > 0 && (
        <Panel>
          <View role="list" testID="entries" style={{ gap: theme.space.lg }}>
            {entries.map((entry) => (
              <View key={entry.seq} role="listitem">
                <Text variant="caption" tone="muted">
                  {t("log.entry", { seq: entry.seq, at: logTime(intl, entry.at) })}
                </Text>
                <Text>{entrySentence(intl, entry)}</Text>
              </View>
            ))}
          </View>
        </Panel>
      )}
      {more !== "idle" && more !== "loading" && <Notice text={t(more)} />}
      {next === null ? (
        entries.length > 0 && (
          <View ref={end} tabIndex={-1}>
            <Text>{t("log.end")}</Text>
          </View>
        )
      ) : (
        <View style={{ alignItems: "flex-start" }}>
          <PillButton label={t("log.more")} onPress={older} disabled={more === "loading"} />
        </View>
      )}
    </>
  );
}

/**
 * The head hash, once, with what it is for. The app checks nothing against
 * it; a copy kept outside the hub is what can show a removed or rewritten
 * entry later.
 */
function Head({ hash }: { hash: string }) {
  const t = useText();
  const theme = useTheme();
  const { announce } = useDevice();
  const copy = () => {
    navigator.clipboard.writeText(hash).then(
      () => announce("log.head_copied"),
      () => announce("log.head_copy_failed"),
    );
  };
  return (
    <Panel>
      <View style={{ gap: theme.space.md }}>
        <View>
          <Text variant="caption" tone="muted">
            {t("log.head_label")}
          </Text>
          <Text selectable testID="head">
            {hash}
          </Text>
        </View>
        <Text>{t("log.head_why")}</Text>
        <View style={{ alignItems: "flex-start" }}>
          <PillButton label={t("log.head_copy")} onPress={copy} />
        </View>
      </View>
    </Panel>
  );
}
