import { List, Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLeave } from "../people/useLeave";
import type { ExportSummary } from "../session/accountExport";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";

/**
 * What the export screen shows. It lives as long as the screen: the file
 * goes to the browser's downloads and nowhere else, so nothing of it stays
 * to show after the screen closes.
 */
type ExportState =
  | { readonly kind: "idle" }
  | { readonly kind: "running" }
  | { readonly kind: "saved"; readonly summary: ExportSummary }
  | { readonly kind: "failed"; readonly problem: Problem };

const OWN = {
  title: "exportData.title",
  body: "exportData.body",
  leavesOut: "exportData.leavesOut",
  notBackup: "exportData.notBackup",
  checks: "exportData.checks",
  export: "exportData.export",
} as const;
const VOICE = {
  title: "exportData.voice.title",
  body: "exportData.voice.body",
  leavesOut: "exportData.voice.leavesOut",
  notBackup: "exportData.voice.notBackup",
  checks: "exportData.voice.checks",
  export: "exportData.voice.export",
} as const;
/** What the file holds, each as an item of a list. */
const OWN_HOLDS = [
  "exportData.holds.account",
  "exportData.holds.profile",
  "exportData.holds.follows",
  "exportData.holds.likes",
  "exportData.holds.posts",
  "exportData.holds.figures",
  "exportData.holds.files",
  "exportData.holds.reports",
  "exportData.holds.decisions",
  "exportData.holds.authorities",
  "exportData.holds.groups",
  "exportData.holds.notifications",
  "exportData.holds.conversations",
  "exportData.holds.collaborations",
  "exportData.holds.money",
  "exportData.holds.usage",
] as const;
const VOICE_HOLDS = [
  "exportData.voice.page",
  "exportData.voice.members",
  "exportData.voice.keys",
  "exportData.voice.posts",
  "exportData.voice.figures",
  "exportData.voice.files",
  "exportData.voice.follows",
  "exportData.voice.complaints",
  "exportData.voice.decisions",
  "exportData.voice.authorities",
  "exportData.voice.projects",
  "exportData.voice.collaborations",
  "exportData.voice.money",
  "exportData.voice.usage",
] as const;

/**
 * Exports the account's data into one file the person keeps, or with
 * `organisation` the data of one they own. Leaving the
 * screen stops an export that runs, so no file arrives later from a screen
 * the person left.
 */
export function ExportScreen({ api, organisation }: { api: AccountApi; organisation?: string }) {
  const [words, holds] = organisation === undefined ? [OWN, OWN_HOLDS] : [VOICE, VOICE_HOLDS];
  const intl = useIntl();
  const leave = useLeave("/account");
  const [state, setState] = useState<ExportState>({ kind: "idle" });
  const running = useRef<AbortController | null>(null);
  useEffect(
    () => () => {
      running.current?.abort();
    },
    [],
  );
  const start = () => {
    if (running.current !== null) return;
    const controller = new AbortController();
    running.current = controller;
    setState({ kind: "running" });
    void api.exportAccount(controller.signal, organisation).then(
      (outcome) => {
        running.current = null;
        if (controller.signal.aborted) return;
        if (outcome.ok && outcome.value === null) {
          // The person closed the dialog without a place for the file.
          setState({ kind: "idle" });
        } else if (outcome.ok && outcome.value !== null) {
          setState({ kind: "saved", summary: outcome.value });
          // The file name holds only ASCII, so it needs no isolation.
          storesFor(api).announcer.say("exportData.announced", { name: outcome.value.name });
        } else if (!outcome.ok) {
          setState({ kind: "failed", problem: outcome.problem });
        }
      },
      () => {
        running.current = null;
        if (!controller.signal.aborted) {
          setState({ kind: "failed", problem: { kind: "unexpected" } });
        }
      },
    );
  };
  const busy = state.kind === "running";
  return (
    <ActionScreen
      testID="export-data"
      back={leave}
      actions={
        <>
          {/* Here and not under the long text above, where it would lie out of view. */}
          {busy && (
            <Text tone="muted" aria-live="polite" testID="export-running">
              {intl.formatMessage({ id: "exportData.wait" })}
            </Text>
          )}
          {state.kind === "saved" && (
            <Text testID="export-saved">
              {intl.formatMessage(
                { id: "exportData.saved" },
                { name: state.summary.name, records: state.summary.records },
              )}
            </Text>
          )}
          {state.kind === "failed" && <ProblemNotice problem={state.problem} />}
          <PillButton
            variant="primary"
            label={intl.formatMessage({ id: busy ? "exportData.exporting" : words.export })}
            onPress={start}
            disabled={busy}
          />
        </>
      }
    >
      <Panel gap="lg">
        <Text variant="headline" level={1}>
          {intl.formatMessage({ id: words.title })}
        </Text>
        <Text>{intl.formatMessage({ id: words.body })}</Text>
        <List testID="export-holds" items={holds.map((id) => intl.formatMessage({ id }))} />
        <Text>{intl.formatMessage({ id: words.leavesOut })}</Text>
        <Text>{intl.formatMessage({ id: words.notBackup })}</Text>
        <Text tone="muted">{intl.formatMessage({ id: words.checks })}</Text>
      </Panel>
    </ActionScreen>
  );
}
