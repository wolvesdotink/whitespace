import { IconButton, Panel, PillButton, Text } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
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

/**
 * Exports the account's data into one file the person keeps. Leaving the
 * screen stops an export that runs, so no file arrives later from a screen
 * the person left.
 */
export function ExportScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const router = useRouter();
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
    void api.exportAccount(controller.signal).then(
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
      actions={
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: busy ? "exportData.exporting" : "exportData.export" })}
          onPress={start}
          disabled={busy}
        />
      }
    >
      <IconButton
        icon="back"
        label={intl.formatMessage({ id: "common.back" })}
        onPress={() => (router.canGoBack() ? router.back() : router.replace("/account"))}
      />
      <Panel gap="lg">
        <Text variant="title" level={1}>
          {intl.formatMessage({ id: "exportData.title" })}
        </Text>
        <Text>{intl.formatMessage({ id: "exportData.body" })}</Text>
        <Text>{intl.formatMessage({ id: "exportData.leavesOut" })}</Text>
        <Text>{intl.formatMessage({ id: "exportData.notBackup" })}</Text>
        <Text tone="muted">{intl.formatMessage({ id: "exportData.checks" })}</Text>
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
      </Panel>
    </ActionScreen>
  );
}
