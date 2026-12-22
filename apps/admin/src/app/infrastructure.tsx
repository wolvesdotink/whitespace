// The Infrastructure section: the project's servers as the operations
// service answers `GET /ops/servers`, the project's volumes as it answers
// `GET /ops/volumes`, a reboot of a declared server through
// `POST /ops/servers/{id}/reboot`, and how it ended through
// `GET /ops/servers/{id}/reboot/{action_id}`. The two lists are read apart:
// a failure of one does not hide the other, and each failure says its
// sentence in its own place. The answers live in the screen's state alone
// and go with it; nothing reaches storage. Every string of the answer is
// shown as text.

import type { StaffOpsClient } from "@whitespace/crypto";
import { Notice, Panel, PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { type Pressable, View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import {
  acceptedSaid,
  endRefusedSaid,
  endSaid,
  type Held,
  type RebootSaid,
  rebootable,
  rebootQuestion,
  refusedSaid,
} from "../infra/reboot";
import {
  type InfraRefusal,
  infraRefusalOf,
  type OpsServer,
  retryAt,
  serverLines,
  statusWord,
} from "../infra/servers";
import { type OpsVolume, volumeLines, volumeStatusWord } from "../infra/volumes";
import { plain } from "../moderation/words";
import { Heading } from "../screens/Heading";
import { readsMeAgain } from "../staff/refusal";
import { sectionsFor } from "../staff/sections";

type ServerRead =
  | { readonly kind: "loading" }
  | { readonly kind: "refused"; readonly refusal: InfraRefusal; readonly retryAt: number | null }
  | { readonly kind: "ready"; readonly servers: readonly OpsServer[] };

type VolumeRead =
  | { readonly kind: "loading" }
  | { readonly kind: "refused"; readonly refusal: InfraRefusal; readonly retryAt: number | null }
  | { readonly kind: "ready"; readonly volumes: readonly OpsVolume[] };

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
        <Lists ops={step.ops} />
      )}
    </>
  );
}

/**
 * One read of each list when the section opens and one for each "Read
 * again", never on a timer. The button stays where it is and usable in
 * every state, so focus stays on it, and a press while a read is out does
 * nothing. The two reads are apart: a failure of one does not hide the other.
 */
function Lists({ ops }: { ops: StaffOpsClient }) {
  const t = useText();
  const { announce, readMe } = useDevice();
  const [serverRead, setServerRead] = useState<ServerRead>({ kind: "loading" });
  const [volumeRead, setVolumeRead] = useState<VolumeRead>({ kind: "loading" });
  const [attempt, setAttempt] = useState(0);
  const readingServers = useRef(false);
  const readingVolumes = useRef(false);
  const held = useRef(new Map<number, Held>());
  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` starts new reads.
  useEffect(() => {
    const abort = new AbortController();
    readingServers.current = true;
    readingVolumes.current = true;
    const serverOk = { current: false };
    const volumeOk = { current: false };
    setServerRead({ kind: "loading" });
    setVolumeRead({ kind: "loading" });
    // Both lists can meet the same refusal: one read of the staff member is enough.
    let meRead = false;
    const readMeOnce = () => {
      if (meRead) return;
      meRead = true;
      void readMe();
    };
    const announceSettled = () => {
      if (readingServers.current || readingVolumes.current || attempt === 0) return;
      if (serverOk.current && volumeOk.current) announce("infra.read_again");
      else if (serverOk.current) announce("infra.servers_read_again");
      else if (volumeOk.current) announce("infra.volumes_read_again");
    };
    void ops.servers(abort.signal).then((answer) => {
      if (abort.signal.aborted) return;
      readingServers.current = false;
      if (answer.ok) {
        setServerRead({ kind: "ready", servers: answer.data.servers });
        serverOk.current = true;
      } else {
        const refusal = infraRefusalOf(answer.error);
        setServerRead({ kind: "refused", refusal, retryAt: retryAt(answer.error) });
        if (readsMeAgain(refusal)) readMeOnce();
      }
      announceSettled();
    });
    void ops.volumes(abort.signal).then((answer) => {
      if (abort.signal.aborted) return;
      readingVolumes.current = false;
      if (answer.ok) {
        setVolumeRead({ kind: "ready", volumes: answer.data.volumes });
        volumeOk.current = true;
      } else {
        const refusal = infraRefusalOf(answer.error);
        setVolumeRead({ kind: "refused", refusal, retryAt: retryAt(answer.error) });
        if (readsMeAgain(refusal)) readMeOnce();
      }
      announceSettled();
    });
    return () => abort.abort();
  }, [ops, attempt]);

  const again = () => {
    if (!readingServers.current && !readingVolumes.current) setAttempt(attempt + 1);
  };

  const servers = serverRead.kind === "ready" ? serverRead.servers : null;

  return (
    <>
      <Text>{t("infra.age")}</Text>
      <View style={{ alignItems: "flex-start" }}>
        <PillButton label={t("infra.read")} onPress={again} />
      </View>
      <ServerList read={serverRead} ops={ops} held={held} />
      <VolumeList read={volumeRead} servers={servers} />
    </>
  );
}

function RefusalBlock({ refusal, at }: { refusal: InfraRefusal; at: number | null }) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  return (
    <View style={{ gap: theme.space.sm }}>
      <Notice text={t(refusal)} />
      {at !== null && (
        <Text>
          {t("infra.retry_at", {
            time: intl.formatTime(at, { timeStyle: "medium" }),
          })}
        </Text>
      )}
    </View>
  );
}

function ServerList({
  read,
  ops,
  held,
}: {
  read: ServerRead;
  ops: StaffOpsClient;
  held: React.RefObject<Map<number, Held>>;
}) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  return (
    <>
      {read.kind === "loading" && <Text>{t("loading")}</Text>}
      {read.kind === "refused" && <RefusalBlock refusal={read.refusal} at={read.retryAt} />}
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
                {rebootable(server) ? (
                  <Reboot ops={ops} server={server} held={held.current} />
                ) : (
                  <Text tone="muted">{t("infra.reboot.undeclared")}</Text>
                )}
              </View>
            ))}
          </View>
        </Panel>
      )}
    </>
  );
}

function VolumeList({ read, servers }: { read: VolumeRead; servers: readonly OpsServer[] | null }) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  return (
    <>
      <Text variant="title" level={2}>
        {t("infra.vol_title")}
      </Text>
      {read.kind === "loading" && <Text>{t("loading")}</Text>}
      {read.kind === "refused" && <RefusalBlock refusal={read.refusal} at={read.retryAt} />}
      {read.kind === "ready" && read.volumes.length === 0 && <Text>{t("infra.vol_empty")}</Text>}
      {read.kind === "ready" && read.volumes.length > 0 && (
        <Panel>
          <View role="list" testID="volumes" style={{ gap: theme.space.lg }}>
            {read.volumes.map((volume) => (
              <View key={volume.id} role="listitem" testID="volume">
                <Text variant="label" level={3}>
                  {plain(volume.name)}
                </Text>
                <Text>{t("infra.status", { status: t(volumeStatusWord(volume.status)) })}</Text>
                {volumeLines(intl, volume, servers).map((line) => (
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

type Stage =
  | { readonly kind: "idle"; readonly said: RebootSaid | null }
  | { readonly kind: "asking" }
  | { readonly kind: "sending" };

/**
 * "Reboot" for one server: a question that takes focus, "Cancel" that sends
 * nothing, and one signed request on confirming. The answer shows below and
 * focus goes back to "Reboot". After an accepted reboot, "Check the reboot"
 * reads how it stands, once per press, never on a timer; it stays where it
 * is, and a press while a read is out does nothing. The page reads the list
 * again only when the operator presses "Read again".
 */
function Reboot({
  ops,
  server,
  held,
}: {
  ops: StaffOpsClient;
  server: OpsServer;
  held: Map<number, Held>;
}) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const { announce, readMe } = useDevice();
  const [stage, setStage] = useState<Stage>({ kind: "idle", said: null });
  const [checking, setChecking] = useState(false);
  const question = useRef<ComponentRef<typeof View>>(null);
  const button = useRef<ComponentRef<typeof Pressable>>(null);
  const toButton = useRef(false);
  const shown = useRef(true);
  useEffect(
    () => () => {
      shown.current = false;
    },
    [],
  );
  useEffect(() => {
    if (stage.kind === "asking") webElement(question.current)?.focus();
    else if (toButton.current) webElement(button.current)?.focus();
    toButton.current = false;
  }, [stage]);

  const send = async () => {
    setStage({ kind: "sending" });
    // Not aborted when the list is read again: the answer still sets `held`.
    const answer = await ops.reboot(server.id);
    let said: RebootSaid;
    if (answer.ok) {
      const accepted = acceptedSaid(answer.data, held.get(server.id));
      said = accepted.said;
      if (accepted.keep === undefined) held.delete(server.id);
      else held.set(server.id, accepted.keep);
    } else {
      said = refusedSaid(answer.error);
    }
    if (!shown.current) return;
    toButton.current = true;
    setStage({ kind: "idle", said });
    if (!said.alert) announce(said.sentence);
    if (said.readMe) void readMe();
  };
  const check = async (action: number) => {
    if (checking) return;
    setChecking(true);
    const answer = await ops.readReboot(server.id, action);
    const end = answer.ok ? endSaid(answer.data, action) : endRefusedSaid(answer.error);
    const now = held.get(server.id);
    // A reboot accepted meanwhile replaced the one read; the answer is not about it.
    if (now?.action === action) held.set(server.id, { ...now, end });
    if (!shown.current) return;
    setChecking(false);
    if (now?.action !== action) return;
    if (!end.alert) announce(end.sentence);
    if (end.readMe) void readMe();
  };
  const name = (label: string) => `${label}: ${plain(server.name)}`;

  if (stage.kind === "idle") {
    const { said } = stage;
    const kept = held.get(server.id);
    const checkLabel = t(checking ? "infra.reboot.checking" : "infra.reboot.check");
    return (
      <View style={{ gap: theme.space.sm, marginTop: theme.space.sm }}>
        {said !== null && <Said said={said} />}
        {kept?.end != null && <Said said={kept.end} />}
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
          <PillButton
            ref={button}
            label={t("infra.reboot")}
            name={name(t("infra.reboot"))}
            onPress={() => setStage({ kind: "asking" })}
          />
          {kept !== undefined && (
            <PillButton
              label={checkLabel}
              name={name(checkLabel)}
              onPress={() => void check(kept.action)}
            />
          )}
        </View>
      </View>
    );
  }
  return (
    <View style={{ gap: theme.space.md, marginTop: theme.space.sm }}>
      <View ref={question} tabIndex={-1}>
        <Text role="alert">{rebootQuestion(intl, server)}</Text>
      </View>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        <PillButton
          label={t("infra.reboot.cancel")}
          name={name(t("infra.reboot.cancel"))}
          disabled={stage.kind === "sending"}
          onPress={() => {
            toButton.current = true;
            setStage({ kind: "idle", said: null });
          }}
        />
        <PillButton
          variant="primary"
          label={t(stage.kind === "sending" ? "infra.reboot.sending" : "infra.reboot.confirm")}
          name={name(t(stage.kind === "sending" ? "infra.reboot.sending" : "infra.reboot.confirm"))}
          disabled={stage.kind === "sending"}
          onPress={() => void send()}
        />
      </View>
    </View>
  );
}

/** A sentence about a reboot, as an alert or as text, and when asking again helps. */
function Said({ said }: { said: RebootSaid }) {
  const t = useText();
  const intl = useIntl();
  const text = said.code === undefined ? t(said.sentence) : t(said.sentence, { code: said.code });
  return (
    <>
      {said.alert ? <Notice text={text} /> : <Text>{text}</Text>}
      {said.retryAt !== null && (
        <Text>
          {t("infra.reboot.retry_at", {
            time: intl.formatTime(said.retryAt, { timeStyle: "medium" }),
          })}
        </Text>
      )}
    </>
  );
}
