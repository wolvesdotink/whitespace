// The Infrastructure section: the project's servers as the operations
// service answers `GET /ops/servers`. The read's outcome lives in the
// screen's state alone and goes with it; nothing reaches storage. Every
// string of the answer is shown as text.

import type { StaffOpsClient } from "@whitespace/crypto";
import { Notice, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import {
  type InfraRefusal,
  infraRefusalOf,
  type OpsServer,
  retryAt,
  serverLines,
  statusWord,
} from "../infra/servers";
import { plain } from "../moderation/words";
import { Heading } from "../screens/Heading";
import { readsMeAgain } from "../staff/refusal";
import { sectionsFor } from "../staff/sections";

type Read =
  | { readonly kind: "loading" }
  | { readonly kind: "refused"; readonly refusal: InfraRefusal; readonly retryAt: number | null }
  | { readonly kind: "ready"; readonly servers: readonly OpsServer[] };

/** The Infrastructure section, for a member whose permissions include `operate_infrastructure`. */
export default function Infrastructure() {
  const t = useText();
  const { step } = useDevice();
  if (step.kind !== "signed_in") return null;
  const allowed = sectionsFor(step.me.permissions).some(
    (section) => section.href === "/infrastructure",
  );
  return (
    <>
      <Heading>{t("infra.title")}</Heading>
      {!allowed ? (
        <Text>{t("infra.not_in_role")}</Text>
      ) : step.ops === null ? (
        <Text>{t("infra.no_service")}</Text>
      ) : (
        <Servers ops={step.ops} />
      )}
    </>
  );
}

/**
 * One read when the section opens and one for each "Read again", never on
 * a timer. The button stays where it is and usable in every state, so
 * focus stays on it, and a press while a read is out does nothing.
 */
function Servers({ ops }: { ops: StaffOpsClient }) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const { announce, readMe } = useDevice();
  const [read, setRead] = useState<Read>({ kind: "loading" });
  const [attempt, setAttempt] = useState(0);
  const reading = useRef(false);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` starts a new read.
  useEffect(() => {
    const abort = new AbortController();
    reading.current = true;
    setRead({ kind: "loading" });
    void ops.servers(abort.signal).then((answer) => {
      if (abort.signal.aborted) return;
      reading.current = false;
      if (answer.ok) {
        setRead({ kind: "ready", servers: answer.data.servers });
        if (attempt > 0) announce("infra.read_again");
        return;
      }
      const refusal = infraRefusalOf(answer.error);
      setRead({ kind: "refused", refusal, retryAt: retryAt(answer.error) });
      if (readsMeAgain(refusal)) void readMe();
    });
    return () => abort.abort();
  }, [ops, attempt]);

  const again = () => {
    if (!reading.current) setAttempt(attempt + 1);
  };
  return (
    <>
      <Text>{t("infra.age")}</Text>
      <View style={{ alignItems: "flex-start" }}>
        <PillButton label={t("infra.read")} onPress={again} />
      </View>
      {read.kind === "loading" && <Text>{t("loading")}</Text>}
      {read.kind === "refused" && (
        <View style={{ gap: theme.space.sm }}>
          <Notice text={t(read.refusal)} />
          {read.retryAt !== null && (
            <Text>
              {t("infra.retry_at", {
                time: intl.formatTime(read.retryAt, { timeStyle: "medium" }),
              })}
            </Text>
          )}
        </View>
      )}
      {read.kind === "ready" && read.servers.length === 0 && <Text>{t("infra.empty")}</Text>}
      {read.kind === "ready" && read.servers.length > 0 && (
        <Panel>
          <View role="list" testID="servers" style={{ gap: theme.space.lg }}>
            {read.servers.map((server) => (
              <View key={server.id} role="listitem" testID="server">
                <Text variant="label" level={2}>
                  {plain(server.name)}
                </Text>
                <Text>{t("infra.status", { status: t(statusWord(server.status)) })}</Text>
                {serverLines(intl, server).map((line) => (
                  <Text key={line} tone="muted">
                    {line}
                  </Text>
                ))}
              </View>
            ))}
          </View>
        </Panel>
      )}
    </>
  );
}
