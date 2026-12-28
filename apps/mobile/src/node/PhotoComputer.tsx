import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { SecretKeyboard } from "../components/SecretKeyboard";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { CopyButton } from "../organisations/CopyButton";
import { useLeave } from "../people/useLeave";
import type { AccountApi, OwnNode } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { type ConnectCode, readConnectCode, shortKey } from "./connectCode";
import { OWN_COMPUTER_OPEN } from "./open";

const ABOUT = [
  "computer.about",
  "computer.aboutChecks",
  "computer.aboutAsked",
  "computer.aboutAddress",
  "computer.aboutOff",
  "computer.aboutRecordings",
  "computer.aboutDeleted",
] as const;

const VOICE_ABOUT = [
  "computer.voice.about",
  "computer.aboutChecks",
  "computer.voice.aboutAsked",
  "computer.voice.aboutAddress",
  "computer.voice.aboutOff",
  "computer.aboutRecordings",
  "computer.voice.aboutDeleted",
] as const;

/** The account screen's way to `PhotoComputerScreen`, once it is open. */
export function PhotoComputerPanel({ disabled }: { disabled: boolean }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  if (!OWN_COMPUTER_OPEN) return null;
  return (
    <Panel gap="lg">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "computer.title" })}
      </Text>
      <Text>{intl.formatMessage({ id: "computer.about" })}</Text>
      <PillButton
        label={intl.formatMessage({ id: "computer.link" })}
        {...linkTo("/photo-computer")}
        disabled={disabled}
      />
    </Panel>
  );
}

type Request = "read" | "connect" | "disconnect";

/**
 * Connects a computer the person chose for their photos, shows how it
 * does, and disconnects it. The screen shows what the hub said it holds:
 * after a lost answer it asks. One request runs at a time. With
 * `organisation`, the computer for its photos, which only its owners connect
 * and disconnect.
 */
export function PhotoComputerScreen({
  api,
  organisation,
}: {
  api: AccountApi;
  organisation?: string;
}) {
  const voice = organisation !== undefined;
  const intl = useIntl();
  const leave = useLeave("/account");
  const { announcer } = storesFor(api);
  /** `undefined` until the hub said. */
  const [node, setNode] = useState<OwnNode | null>();
  const [connects, setConnects] = useState(!voice);
  const [running, setRunning] = useState<Request | null>(null);
  const [failed, setFailed] = useState<{ request: Request; problem: Problem } | null>(null);
  const [renewing, setRenewing] = useState(false);
  const busy = useRef(false);
  const start = useRef<FocusTarget>(null);

  const run = useCallback(
    /** `answeredAt` is when the computer last answered, before a new code for it. */
    async (request: Request, code: ConnectCode | null = null, answeredAt = 0) => {
      if (busy.current) return;
      busy.current = true;
      setRunning(request);
      setFailed(null);
      const asked = await {
        read: async () => {
          if (organisation === undefined) return api.readNode();
          const page = await api.organisations.read(organisation);
          if (!page.ok) return page;
          setConnects(page.value.role === "owner");
          return api.readNode(organisation);
        },
        connect: () => api.connectNode(code?.text ?? "", organisation),
        disconnect: () => api.disconnectNode(organisation),
      }[request]();
      // The answer was lost, or the hub knows of a computer that this screen does not.
      const behind =
        !asked.ok &&
        (["unreachable", "server"].includes(asked.problem.kind) ||
          (asked.problem.kind === "node" && asked.problem.code === "node_conflict"));
      const answer = behind && request !== "read" ? await api.readNode(organisation) : asked;
      busy.current = false;
      setRunning(null);
      if (answer.ok) setNode(answer.value);
      const now = answer.ok ? answer.value : undefined;
      const done =
        asked.ok ||
        (request === "disconnect" && now === null) ||
        (request === "connect" &&
          now?.provider_id === code?.provider &&
          now?.base_url === code?.address &&
          // An answer since then says that this code was checked.
          (now?.answered_at ?? 0) > answeredAt);
      if (!done) setFailed({ request, problem: asked.problem });
      if (!done || request === "read") return;
      setRenewing(false);
      announcer.say(request === "connect" ? "computer.connected" : "computer.disconnected");
      focus(start.current);
    },
    [api, organisation, announcer],
  );
  useEffect(() => void run("read"), [run]);
  const notice = failed !== null && (
    <ProblemNotice
      problem={failed.problem}
      testID="photo-computer-problem"
      {...(node === undefined && {
        action: {
          label: intl.formatMessage({ id: "common.tryAgain" }),
          onPress: () => void run("read"),
        },
      })}
    />
  );

  return (
    <ActionScreen testID="photo-computer" back={leave}>
      <View ref={start} tabIndex={-1}>
        <Text variant="title" level={1}>
          {intl.formatMessage({ id: voice ? "computer.voice.title" : "computer.title" })}
        </Text>
      </View>
      {node === null && !connects && (
        <Text>{intl.formatMessage({ id: "computer.voice.none" })}</Text>
      )}
      {node != null && (
        <Connected
          node={node}
          voice={voice}
          connects={connects}
          renewing={renewing}
          onRenew={() => setRenewing(!renewing)}
          onDisconnect={() => void run("disconnect")}
          notice={failed?.request === "disconnect" && notice}
        />
      )}
      <Panel gap="md">
        {(voice ? VOICE_ABOUT : ABOUT).map((id) => (
          <Text key={id}>{intl.formatMessage({ id })}</Text>
        ))}
      </Panel>
      {connects && (node === null || (node !== undefined && renewing)) && (
        <Connect
          hub={api.hub}
          account={organisation ?? api.account}
          onConnect={(code) => void run("connect", code, node?.answered_at)}
        />
      )}
      <Text tone="muted" aria-live="polite">
        {running !== null &&
          intl.formatMessage({
            id: running === "connect" ? "computer.connecting" : "computer.reading",
          })}
      </Text>
      {failed?.request !== "disconnect" && notice}
    </ActionScreen>
  );
}

/**
 * Whether the computer answered the hub's last check, when it last did, and
 * until when its photos last, or lasted, if it refuses to keep them.
 */
export function NodeHealth({ node }: { node: OwnNode }) {
  const intl = useIntl();
  const says = (id: MessageId, at: number) => (
    <Text>{intl.formatMessage({ id }, { date: new Date(at * 1000) })}</Text>
  );
  const until = node.refused_until;
  const over = until !== null && until * 1000 <= Date.now();
  return (
    <>
      {says(node.answering ? "computer.answers" : "computer.silent", node.answered_at)}
      {until !== null && says(over ? "computer.refusesOver" : "computer.refuses", until)}
    </>
  );
}

function Connected({
  node,
  voice,
  connects,
  renewing,
  onRenew,
  onDisconnect,
  notice,
}: {
  node: OwnNode;
  /** Whether it is an organisation's. */
  voice: boolean;
  /** Whether the person may connect and disconnect it. */
  connects: boolean;
  renewing: boolean;
  onRenew: () => void;
  onDisconnect: () => void;
  /** Why the last disconnect failed. */
  notice: ReactNode;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation(node.provider_id);
  return (
    <Panel gap="md" testID="photo-computer-state">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: voice ? "computer.voice.yours" : "computer.yours" })}
      </Text>
      <Text selectable>{node.base_url}</Text>
      <Text>{intl.formatMessage({ id: "computer.key" }, { key: shortKey(node.provider_id) })}</Text>
      <Text>
        {intl.formatMessage({ id: "computer.since" }, { date: new Date(node.connected_at * 1000) })}
      </Text>
      <NodeHealth node={node} />
      <Text tone="muted">
        {intl.formatMessage({ id: connects ? "computer.checks" : "computer.voice.owners" })}
      </Text>
      {connects && (
        <PillButton
          label={intl.formatMessage({ id: "computer.renew" })}
          expanded={renewing}
          onPress={onRenew}
        />
      )}
      {connects &&
        (confirming ? (
          <Confirm
            question={intl.formatMessage({ id: "computer.disconnectAsk" })}
            confirmLabel={intl.formatMessage({ id: "computer.disconnect" })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={onDisconnect}
            onCancel={cancel}
          />
        ) : (
          <PillButton
            ref={trigger}
            label={intl.formatMessage({ id: "computer.disconnect" })}
            onPress={ask}
          />
        ))}
      {notice}
    </Panel>
  );
}

/** What the command on the computer needs, and the field for the code it prints. */
function Connect({
  hub: { address, keyId },
  account,
  onConnect,
}: {
  hub: AccountApi["hub"];
  /** The person, or the organisation, whose photos go there. */
  account: string;
  onConnect: (code: ConnectCode) => void;
}) {
  const intl = useIntl();
  const [text, setText] = useState("");
  const code = useMemo(() => readConnectCode(text), [text]);
  const fault =
    text.trim() === ""
      ? null
      : code === null
        ? "malformed"
        : code.account !== account
          ? "wrong_account"
          : code.hub !== keyId
            ? "wrong_audience"
            : null;
  const command = `ws-node --connect ${keyId} ${account} https://`;
  return (
    <Panel gap="lg" testID="photo-computer-connect">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "computer.connectTitle" })}
      </Text>
      <Text>{intl.formatMessage({ id: "computer.needs" })}</Text>
      <Text>{intl.formatMessage({ id: "computer.stepSetUp" })}</Text>
      <Value what="computer.hubAddress" value={address} />
      <Text>{intl.formatMessage({ id: "computer.stepCommand" })}</Text>
      <Value what="computer.command" value={command} />
      <Text>{intl.formatMessage({ id: "computer.stepParts" })}</Text>
      <Value what="computer.hubKey" value={keyId} />
      <Value what="computer.account" value={account} />
      <SecretKeyboard>
        <TextField
          testID="connect-code"
          label={intl.formatMessage({ id: "computer.code" })}
          hint={intl.formatMessage({ id: "computer.codeHint" })}
          value={text}
          onChangeText={setText}
          multiline
          rows={3}
          autoCapitalize="none"
          autoComplete="off"
          autoCorrect={false}
          spellCheck={false}
          {...(fault !== null && {
            error: intl.formatMessage({ id: messageOf({ kind: "node", code: fault }).id }),
          })}
        />
      </SecretKeyboard>
      {code !== null && fault === null && (
        <>
          <View testID="connect-names" aria-live="polite">
            <Text>{intl.formatMessage({ id: "computer.names" }, { address: code.address })}</Text>
            <Text>
              {intl.formatMessage({ id: "computer.key" }, { key: shortKey(code.provider) })}
            </Text>
          </View>
          <PillButton
            variant="primary"
            label={intl.formatMessage({ id: "computer.connect" })}
            onPress={() => onConnect(code)}
          />
        </>
      )}
    </Panel>
  );
}

/** A value to take to the computer, with the button that copies it. */
function Value({ what, value }: { what: MessageId; value: string }) {
  const intl = useIntl();
  const theme = useTheme();
  const name = intl.formatMessage({ id: what });
  return (
    <View style={{ gap: theme.space.xs }}>
      <Text variant="label">{name}</Text>
      <Text selectable>{value}</Text>
      <View style={{ alignItems: "flex-start" }}>
        <CopyButton text={value} what={name} copy="computer.copy" share="computer.share" />
      </View>
    </View>
  );
}
