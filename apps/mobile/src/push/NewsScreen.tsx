import type { MessageId } from "@whitespace/i18n";
import { Panel, Text } from "@whitespace/ui";
import { type ReactNode, useMemo, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { Choice } from "../components/Choice";
import { HeldChoice, type HeldSetting } from "../components/HeldChoice";
import { ProblemNotice } from "../components/ProblemNotice";
import { MESSAGES_OFFERED } from "../messages/offered";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { hoursOfDay, isWithin, utcHourOf } from "./hours";
import { PushControl, usePushTexts } from "./PushControl";
import type { News, PushChoices, PushTexts, QuietHours } from "./push";

const EVENING = 18;
const NIGHT = { from: 22, to: 7 };

function newsSetting(texts: PushTexts): HeldSetting<News["when"]> {
  const when = (answer: Outcome<PushChoices>): Outcome<News["when"]> =>
    answer.ok ? { ok: true, value: answer.value.news.when } : answer;
  return {
    choices: [
      { value: "off", label: "news.off", holds: "news.offNow" },
      { value: "as_it_happens", label: "news.asItHappens", holds: "news.asItHappensNow" },
      { value: "daily", label: "news.daily", holds: "news.dailyNow" },
    ],
    read: async (api) => when(await storesFor(api).push.readChoices()),
    save: async (api, wanted) => {
      const news: News =
        wanted === "daily" ? { when: wanted, hour: utcHourOf(EVENING) } : { when: wanted };
      return when(await storesFor(api).push.chooseNews(news, texts));
    },
  };
}

function messagesSetting(texts: PushTexts): HeldSetting<"off" | "on"> {
  const held = (answer: Outcome<PushChoices>): Outcome<"off" | "on"> =>
    answer.ok ? { ok: true, value: answer.value.messages ? "on" : "off" } : answer;
  return {
    choices: [
      { value: "off", label: "messagePush.off", holds: "messagePush.offNow" },
      { value: "on", label: "messagePush.on", holds: "messagePush.onNow" },
    ],
    read: async (api) => held(await storesFor(api).push.readChoices()),
    save: async (api, wanted) =>
      held(await storesFor(api).push.chooseMessages(wanted === "on", texts)),
  };
}

function quietSetting(texts: PushTexts): HeldSetting<QuietHours["when"]> {
  const when = (answer: Outcome<PushChoices>): Outcome<QuietHours["when"]> =>
    answer.ok ? { ok: true, value: answer.value.quiet_hours.when } : answer;
  return {
    choices: [
      { value: "off", label: "quietHours.off", holds: "quietHours.offNow" },
      { value: "daily", label: "quietHours.on", holds: "quietHours.onNow" },
    ],
    read: async (api) => when(await storesFor(api).push.readChoices()),
    save: async (api, wanted) => {
      const hours: QuietHours =
        wanted === "daily"
          ? { when: wanted, from: utcHourOf(NIGHT.from), to: utcHourOf(NIGHT.to) }
          : { when: wanted };
      return when(await storesFor(api).push.chooseQuietHours(hours, texts));
    },
  };
}

/** Shows and changes when the account's devices tell of something new, and of messages, and when of neither. */
export function NewsScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const leave = useLeave("/account");
  const { push } = storesFor(api);
  const texts = usePushTexts();
  const news = useMemo(() => newsSetting(texts), [texts]);
  const messages = useMemo(() => messagesSetting(texts), [texts]);
  const quiet = useMemo(() => quietSetting(texts), [texts]);
  // For all hours: the two quiet ones are saved together, so neither changes while the other is.
  const [saving, setSaving] = useState(false);
  const { news: chosen, quiet_hours: hours } = useSnapshot(push).choices ?? {};
  return (
    <ActionScreen testID="news" back={leave}>
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: "news.title" })}
      </Text>
      {/* First, so that a person knows whether this device tells them anything before they choose when. */}
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "account.deviceTitle" })}
        </Text>
        <PushControl push={push} />
      </Panel>
      <Panel gap="lg">
        <Text>{intl.formatMessage({ id: "news.body" })}</Text>
        <Text>{intl.formatMessage({ id: "news.everyDevice" })}</Text>
        <HeldChoice
          api={api}
          setting={news}
          question="news.question"
          description={["news.sameText"]}
          testID="news-choice"
        />
        {chosen?.when === "daily" && (
          <Hour
            api={api}
            saving={saving}
            onSaving={setSaving}
            hour={chosen.hour}
            holds="news.hour"
            change="news.changeHour"
            save={(hour) => push.chooseNews({ when: "daily", hour }, texts)}
            testID="news-hours"
          >
            <Text tone="muted">{intl.formatMessage({ id: "news.clocks" })}</Text>
          </Hour>
        )}
      </Panel>
      {MESSAGES_OFFERED && (
        <Panel gap="lg">
          <HeldChoice
            api={api}
            setting={messages}
            question="messagePush.question"
            description={["messagePush.rhythm", "messagePush.sameText"]}
            testID="message-push-choice"
          />
        </Panel>
      )}
      <Panel gap="lg">
        <HeldChoice
          api={api}
          setting={quiet}
          question="quietHours.question"
          description={["quietHours.meanwhile", "quietHours.warnings"]}
          testID="quiet-hours-choice"
        />
        {hours?.when === "daily" && (
          <>
            <Hour
              api={api}
              saving={saving}
              onSaving={setSaving}
              hour={hours.from}
              not={hours.to}
              holds="quietHours.from"
              change="quietHours.changeFrom"
              save={(from) => push.chooseQuietHours({ ...hours, from }, texts)}
              testID="quiet-hours-from"
            />
            <Hour
              api={api}
              saving={saving}
              onSaving={setSaving}
              hour={hours.to}
              not={hours.from}
              holds="quietHours.to"
              change="quietHours.changeTo"
              save={(to) => push.chooseQuietHours({ ...hours, to }, texts)}
              testID="quiet-hours-to"
            />
            {chosen?.when === "daily" && isWithin(chosen.hour, hours) && (
              <Text>{intl.formatMessage({ id: "quietHours.dailyInside" })}</Text>
            )}
            <Text tone="muted">{intl.formatMessage({ id: "quietHours.clocks" })}</Text>
          </>
        )}
      </Panel>
      <Panel gap="lg">
        <Text>{intl.formatMessage({ id: "news.whoLearns" })}</Text>
        <Text>{intl.formatMessage({ id: "news.noted" })}</Text>
        {MESSAGES_OFFERED && <Text>{intl.formatMessage({ id: "messagePush.noted" })}</Text>}
      </Panel>
    </ActionScreen>
  );
}

/** An hour that the hub holds in UTC, by the clock of this device. `not` is one that it cannot be. */
function Hour({
  api,
  saving,
  onSaving,
  hour,
  not,
  holds,
  change,
  save,
  children,
  testID,
}: {
  api: AccountApi;
  saving: boolean;
  onSaving: (saving: boolean) => void;
  hour: number;
  not?: number;
  holds: Extract<MessageId, "news.hour" | "quietHours.from" | "quietHours.to">;
  change: MessageId;
  save: (hour: number) => Promise<Outcome<PushChoices>>;
  children?: ReactNode;
  testID: string;
}) {
  const intl = useIntl();
  const [failed, setFailed] = useState<{ problem: Problem; wanted: number } | null>(null);
  const hours = hoursOfDay();
  const timeOf = (wanted: number) =>
    intl.formatTime(hours.find(({ utc }) => utc === wanted)?.at, { timeStyle: "short" });
  const choose = async (wanted: number) => {
    onSaving(true);
    setFailed(null);
    const answer = await save(wanted);
    onSaving(false);
    if (answer.ok) storesFor(api).announcer.say(holds, { time: timeOf(wanted) });
    else setFailed({ problem: answer.problem, wanted });
  };
  return (
    <Choice
      chosen={intl.formatMessage({ id: holds }, { time: timeOf(hour) })}
      change={intl.formatMessage({ id: change })}
      choices={hours
        .filter(({ utc }) => utc !== not)
        .map(({ utc }) => ({ key: `${utc}`, label: timeOf(utc) }))}
      editable={!saving}
      onChoose={(key) => void choose(Number(key))}
      testID={testID}
    >
      {children}
      {failed !== null && failed.wanted !== not && !saving && (
        <ProblemNotice
          problem={failed.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void choose(failed.wanted),
          }}
        />
      )}
    </Choice>
  );
}
