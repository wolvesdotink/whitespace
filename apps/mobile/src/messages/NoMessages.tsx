import type { MessageId } from "@whitespace/i18n";
import { EmptyState, PillButton } from "@whitespace/ui";
import { useCallback, useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { ProblemNotice } from "../components/ProblemNotice";
import type { Device } from "../devices/devices";
import { KeyAct } from "../passkeys/KeyAct";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import type { BackupSnapshot, BackupStore } from "./backup";

/**
 * Where messages from before this device signed in can be. `backup`: the hub
 * has one of another device. `devices`: only on a device that signed in
 * before and still acts. `blocked`: of those that signed in before none acts
 * any more, and one of them is blocked. `ended`: all of them are signed out.
 * `nowhere`: this is the first device.
 */
type Before = "backup" | "devices" | "blocked" | "ended" | "nowhere";

function beforeOf(others: BackupSnapshot["others"], devices: readonly Device[]): Before {
  if (others !== "none") return "backup";
  const own = devices.find((device) => device.own);
  if (own === undefined) return "nowhere";
  const older = devices.filter((device) => !device.own && device.signedInAt < own.signedInAt);
  if (older.length === 0) return "nowhere";
  const listed = older.filter(({ endedAt }) => endedAt === null);
  if (listed.length === 0) return "ended";
  return listed.some(({ pausedUntil }) => pausedUntil === null) ? "devices" : "blocked";
}

/** The app does not know whether there ever were messages, so the texts say "if". */
const TEXTS: Record<Before | "unread", readonly [title: MessageId, body: MessageId]> = {
  backup: ["messages.noneHere.title", "messages.noneHere.backup"],
  devices: ["messages.noneHere.title", "messages.noneHere.devices"],
  blocked: ["messages.noneHere.title", "messages.noneHere.blocked"],
  ended: ["messages.noneHere.title", "messages.noneHere.ended"],
  nowhere: ["messages.emptyTitle", "messages.emptyBody"],
  unread: ["messages.noneHere.title", "messages.noneHere.unread"],
};

/**
 * That this device has no messages, and where those from before it signed in
 * are. It asks again whenever the page comes to the `front`, since the person
 * may have turned the backup on elsewhere meanwhile. What it could not read it
 * does not guess.
 */
export function NoMessages({
  api,
  store,
  front,
  hasChats,
}: {
  api: AccountApi;
  store: BackupStore;
  front: boolean;
  /** Whether chats without a message stand below, which say that themselves. */
  hasChats: boolean;
}) {
  const intl = useIntl();
  const { devices } = storesFor(api);
  const { others } = useSnapshot(store);
  const listed = useSnapshot(devices).meta?.devices ?? [];
  /** Why it could not look the last time, once it did. */
  const [asked, setAsked] = useState<{ readonly problem: Problem | null } | null>(null);
  const [busy, setBusy] = useState(false);
  const look = useCallback(async () => {
    setBusy(true);
    const [problem] = await Promise.all([store.look(), devices.refresh()]);
    const { first } = devices.getSnapshot();
    setAsked({ problem: problem ?? (first.kind === "error" ? first.problem : null) });
    setBusy(false);
  }, [store, devices]);
  useEffect(() => {
    if (front) void look();
  }, [front, look]);
  if (asked === null) return null;
  const { problem } = asked;
  const isBackup = others !== null && others !== "none";
  const before = problem !== null && !isBackup ? "unread" : beforeOf(others, listed);
  if (before === "nowhere" && hasChats) return null;
  const [title, body] = TEXTS[before];
  return (
    <>
      <EmptyState
        icon="message"
        title={intl.formatMessage({ id: title })}
        body={intl.formatMessage({ id: body })}
      />
      {before === "unread" && (
        <>
          {problem !== null && <ProblemNotice problem={problem} />}
          <PillButton
            label={intl.formatMessage({ id: "common.tryAgain" })}
            onPress={() => void look()}
            disabled={busy}
          />
        </>
      )}
      {before === "backup" && (
        <KeyAct
          api={api}
          ask="messages.restore.bring"
          why="messages.backup.words"
          act={store.restore}
        />
      )}
    </>
  );
}
