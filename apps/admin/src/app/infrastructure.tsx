// The Infrastructure section: the project's servers as the operations
// service answers `GET /ops/servers`, the project's volumes as it answers
// `GET /ops/volumes`, the hub's programs and their versions as it answers
// `GET /ops/programs`, the load of each server as it answers
// `GET /ops/servers/{id}/load`, a reboot of a declared server through
// `POST /ops/servers/{id}/reboot`, and how it ended through
// `GET /ops/servers/{id}/reboot/{action_id}`, if the service says that it
// acts on servers. The lists are read apart:
// a failure of one does not hide the others, and each failure says its
// sentence in its own place. The answers live in the screen's state alone
// and go with it; nothing reaches storage. Every string of the answer is
// shown as text.

import type { ApiError } from "@whitespace/api-client";
import type { StaffOpsClient } from "@whitespace/crypto";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { Notice, Panel, PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, type ReactNode, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { type Pressable, View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { loadSaid, NO_LOADS, readLoads } from "../infra/load";
import {
  type OpsProgram,
  programLines,
  programStatusWord,
  versionsSentence,
} from "../infra/programs";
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

type Read<T> =
  | { readonly kind: "loading" }
  | { readonly kind: "refused"; readonly refusal: InfraRefusal; readonly retryAt: number | null }
  | { readonly kind: "ready"; readonly items: readonly T[] };

const LOADING = { kind: "loading" } as const;

function refusedRead(error: ApiError): Extract<Read<never>, { kind: "refused" }> {
  return { kind: "refused", refusal: infraRefusalOf(error), retryAt: retryAt(error) };
}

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
 * nothing. The reads are apart: a failure of one does not hide the others.
 */
function Lists({ ops }: { ops: StaffOpsClient }) {
  const t = useText();
  const intl = useIntl();
  const { announce, readMe } = useDevice();
  const [servers, setServers] = useState<Read<OpsServer>>(LOADING);
  const [volumes, setVolumes] = useState<Read<OpsVolume>>(LOADING);
  const [programs, setPrograms] = useState<Read<OpsProgram & { readonly id: string }>>(LOADING);
  const [loads, setLoads] = useState(NO_LOADS);
  const [actions, setActions] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const reading = useRef(false);
  const held = useRef(new Map<number, Held>());
  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` starts new reads.
  useEffect(() => {
    const abort = new AbortController();
    const { signal } = abort;
    /** Shows a list as soon as it is read, whatever the others do. */
    const show = <T,>(read: Read<T>, set: (read: Read<T>) => void) => {
      if (!signal.aborted) set(read);
      return read;
    };
    reading.current = true;
    setServers(LOADING);
    setVolumes(LOADING);
    setPrograms(LOADING);
    setLoads(NO_LOADS);
    const serversRead = ops.servers(signal).then((answer) => {
      if (answer.ok && !signal.aborted) setActions(answer.data.actions);
      return show<OpsServer>(
        answer.ok ? { kind: "ready", items: answer.data.servers } : refusedRead(answer.error),
        setServers,
      );
    });
    void Promise.all([
      serversRead,
      serversRead.then(async (read) => {
        if (read.kind !== "ready") return read;
        const ended = await readLoads(ops, read.items, signal, setLoads);
        return ended === null ? { kind: "ready" as const } : refusedRead(ended);
      }),
      ops
        .volumes(signal)
        .then((answer) =>
          show(
            answer.ok ? { kind: "ready", items: answer.data.volumes } : refusedRead(answer.error),
            setVolumes,
          ),
        ),
      ops.programs(signal).then((answer) =>
        show(
          answer.ok
            ? {
                kind: "ready",
                items: answer.data.programs.map((program) => ({
                  ...program,
                  id: `${program.name} ${program.host}`,
                })),
              }
            : refusedRead(answer.error),
          setPrograms,
        ),
      ),
    ]).then((reads) => {
      if (signal.aborted) return;
      reading.current = false;
      if (reads.some((read) => read.kind === "refused" && readsMeAgain(read.refusal))) {
        void readMe();
      }
      if (attempt === 0) return;
      const ready = reads.filter((read) => read.kind === "ready").length;
      if (ready === reads.length) announce("infra.read_again");
      else if (ready > 0) announce("infra.part_read_again");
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
      {servers.kind === "ready" && !actions && <Text>{t("infra.reboot.actions_off")}</Text>}
      <Text>{t("infra.load.about")}</Text>
      {loads.ended !== null && (
        <>
          <Text>{t("infra.load.refused")}</Text>
          <RefusalBlock refusal={infraRefusalOf(loads.ended)} at={retryAt(loads.ended)} />
        </>
      )}
      <List
        read={servers}
        empty="infra.empty"
        name="server"
        level={2}
        status={(server) => statusWord(server.status)}
        lines={(server) => [...serverLines(intl, server), ...loadSaid(intl, server, loads)]}
        end={(server) =>
          !actions ? null : rebootable(server) ? (
            <Reboot ops={ops} server={server} held={held.current} />
          ) : (
            <Text tone="muted">{t("infra.reboot.undeclared")}</Text>
          )
        }
      />
      <Text variant="title" level={2}>
        {t("infra.vol_title")}
      </Text>
      <List
        read={volumes}
        empty="infra.vol_empty"
        name="volume"
        level={3}
        status={(volume) => volumeStatusWord(volume.status)}
        lines={(volume) =>
          volumeLines(intl, volume, servers.kind === "ready" ? servers.items : null)
        }
      />
      <Text variant="title" level={2}>
        {t("infra.prog_title")}
      </Text>
      <Text>{t("infra.prog_intro")}</Text>
      {programs.kind === "ready" && <Text>{t(versionsSentence(programs.items))}</Text>}
      <List
        read={programs}
        name="program"
        level={3}
        status={programStatusWord}
        lines={(program) => programLines(intl, program)}
      />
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

/** One list: that it is read, why it is not here, that it is empty, or its entries. */
function List<T extends { readonly id: number | string; readonly name: string }>({
  read,
  empty,
  name,
  level,
  status,
  lines,
  end,
}: {
  read: Read<T>;
  /** What an empty list says; none for a list that never is. */
  empty?: AdminMessageId;
  /** The test id of an entry; the list's is its plural. */
  name: "server" | "volume" | "program";
  level: 2 | 3;
  status: (item: T) => AdminMessageId;
  lines: (item: T) => readonly string[];
  /** What stands below an entry's lines. */
  end?: (item: T) => ReactNode;
}) {
  const t = useText();
  const theme = useTheme();
  if (read.kind === "loading") return <Text>{t("loading")}</Text>;
  if (read.kind === "refused") return <RefusalBlock refusal={read.refusal} at={read.retryAt} />;
  if (read.items.length === 0 && empty !== undefined) return <Text>{t(empty)}</Text>;
  return (
    <Panel>
      <View role="list" testID={`${name}s`} style={{ gap: theme.space.lg }}>
        {read.items.map((item) => (
          <View key={item.id} role="listitem" testID={name}>
            <Text variant="label" level={level}>
              {plain(item.name)}
            </Text>
            <Text>{t("infra.status", { status: t(status(item)) })}</Text>
            {lines(item).map((line) => (
              <Text key={line} tone="muted">
                {line}
              </Text>
            ))}
            {end?.(item)}
          </View>
        ))}
      </View>
    </Panel>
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
