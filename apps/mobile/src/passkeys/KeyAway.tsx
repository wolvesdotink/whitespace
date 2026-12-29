import type { KeyFrom } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Checkbox, List, Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { type EntriesWords, PagedEntries } from "../components/PagedEntries";
import { ProblemNotice } from "../components/ProblemNotice";
import { REPLACE_PATH } from "../devices/replacement";
import { EMAIL_PATH } from "../email/email";
import { useComesBack } from "../email/useComesBack";
import { useLinkTo } from "../navigation/useLinkTo";
import type { AccountApi, Outcome } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { AddKeyFile } from "./KeyFile";
import { dayOf, namedOr } from "./passkeys";
import { useStep } from "./useChange";
import { useFileQuestion, useOneAtATime, useQuestion } from "./useQuestion";

const WORDS: EntriesWords = { loading: "passkeys.loading", empty: "away.none", rule: null };

const LOSS = {
  yes: "away.costLossMail",
  no: "away.costLoss",
  unknown: "away.costLossUnknown",
} as const;

/** So many keys the person needs somewhere else, or losing one loses the account. */
const NEEDED = 2;

/**
 * Leads to an account that nothing on the person's phone opens, for somebody
 * who fears a person who knows the code of that phone. First come two keys
 * that the phone cannot get at and that each opened the account, and then a
 * new key for the account that only they open. The person says which these
 * are: neither the app nor the hub can tell where a passkey or a file lies.
 * What they tick is forgotten with the page, and does nothing by itself.
 */
export function KeyAway({ api, leave }: { api: AccountApi; leave: () => void }) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const linkTo = useLinkTo();
  const { passkeys, announcer } = storesFor(api);
  const { items, meta } = useSnapshot(passkeys);
  const [ticked, setTicked] = useState<readonly string[]>([]);
  const { busy, problem, during } = useStep();
  const sheet = useQuestion(api.passkeys.question);
  const file = useFileQuestion(api.passkeys.keyFile);
  const once = useOneAtATime();
  const comesBack = useComesBack(api);
  const costs = ["away.costKeys", "away.costActs", LOSS[comesBack], "away.costStill"] as const;
  useEffect(() => {
    void passkeys.refresh();
  }, [passkeys]);

  const away = items.filter(({ id }) => ticked.includes(id));
  const untried = away.filter(({ opened }) => !opened);
  const untriedPasskeys = untried.filter(({ credentialId }) => credentialId !== null);
  const isReady = away.length >= NEEDED && untried.length === 0;
  const nameOf = (name: string) => namedOr(name, say("passkeys.noName"));
  // The hub notes that a key opened the account once a device says so.
  const tryOne = (take: () => Promise<Outcome<KeyFrom>>, says: MessageId) =>
    once(async () => {
      const answer = await during(async () => {
        const used = await take();
        return used.ok ? api.withRootKey(used.value, async () => null) : used;
      });
      if (!answer.ok) return;
      await passkeys.refresh();
      announcer.say(says);
    });
  return (
    <ActionScreen testID="key-away" back={leave}>
      <Text variant="title" level={1}>
        {say("away.title")}
      </Text>
      <Text>{say("away.intro")}</Text>
      <Panel gap="md">
        <Text variant="title" level={2}>
          {say("away.costsTitle")}
        </Text>
        <List items={costs.map(say)} />
      </Panel>
      {meta?.holdsRootKey === true && items.length === 0 ? (
        <Panel gap="md">
          <Text>{say("away.first")}</Text>
          <PillButton label={say("account.keep")} {...linkTo("/recovery-phrase")} />
        </Panel>
      ) : (
        <>
          <Panel gap="md">
            <Text variant="title" level={2}>
              {say("away.twoTitle")}
            </Text>
            <Text>{say("away.twoBody")}</Text>
            {items.length > 0 && <Text>{say("away.tick")}</Text>}
            <PagedEntries list={passkeys} words={WORDS} testID="key-away">
              {({ id, name, madeAt, opened }) => (
                <Checkbox
                  testID="away-key"
                  label={intl.formatMessage(
                    { id: "replace.passkey" },
                    { name: nameOf(name), date: dayOf(intl, madeAt) },
                  )}
                  {...(!opened && { hint: say("replace.passkeyUnused") })}
                  checked={ticked.includes(id)}
                  onChange={(on) =>
                    setTicked(on ? [...ticked, id] : ticked.filter((one) => one !== id))
                  }
                  disabled={busy}
                />
              )}
            </PagedEntries>
            {untried.length > 0 && <Text>{say("away.tryBody")}</Text>}
            {problem !== null && !busy && <ProblemNotice problem={problem} />}
            {untried.length > untriedPasskeys.length && (
              <PillButton
                label={say("away.tryFile")}
                onPress={() => void tryOne(file.choose, "away.fileOpens")}
                disabled={busy}
              />
            )}
            {/* Some browsers never say that somebody closed the dialog. */}
            {file.isAsked && <PillButton label={say("common.cancel")} onPress={file.close} />}
            {untriedPasskeys.length > 0 && api.passkeys.offered && (
              <PillButton
                label={say(sheet.isAsked ? "passkey.busy" : "away.tryPasskey")}
                onPress={() =>
                  void tryOne(
                    () => sheet.ask(() => api.passkeys.use(untriedPasskeys)),
                    "passkeys.opens",
                  )
                }
                disabled={busy}
              />
            )}
          </Panel>
          {meta !== undefined && <AddKeyFile api={api} />}
          <Panel gap="md">
            <Text variant="title" level={2}>
              {say("away.newTitle")}
            </Text>
            {isReady ? (
              <>
                <Text>
                  {intl.formatMessage(
                    { id: "away.newBody" },
                    { names: intl.formatList(away.map(({ name }) => nameOf(name))) },
                  )}
                </Text>
                <Text>{say("away.newWhy")}</Text>
                <PillButton label={say("replace.title")} {...linkTo(REPLACE_PATH)} />
              </>
            ) : (
              <Text>{say("away.newNotYet")}</Text>
            )}
          </Panel>
        </>
      )}
      {comesBack !== "no" && (
        <Panel gap="md">
          <Text variant="title" level={2}>
            {say("away.mailTitle")}
          </Text>
          <Text>{say("away.mailBody")}</Text>
          <PillButton label={say("email.look")} {...linkTo(EMAIL_PATH)} />
        </Panel>
      )}
      <Panel gap="md">
        <Text variant="title" level={2}>
          {say("away.phoneTitle")}
        </Text>
        <Text>{say("away.phoneBody")}</Text>
      </Panel>
    </ActionScreen>
  );
}
