import { Panel, Text } from "@whitespace/ui";
import { useMemo, useState } from "react";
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
import { hoursOfDay, utcHourOf } from "./hours";
import { PushControl, usePushTexts } from "./PushControl";
import type { News, PushChoices, PushTexts } from "./push";

const EVENING = 18;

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

/** Shows and changes when the account's devices tell of something new, and of messages. */
export function NewsScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const leave = useLeave("/account");
  const { push } = storesFor(api);
  const texts = usePushTexts();
  const news = useMemo(() => newsSetting(texts), [texts]);
  const messages = useMemo(() => messagesSetting(texts), [texts]);
  const chosen = useSnapshot(push).choices?.news;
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
        {chosen?.when === "daily" && <Hour api={api} hour={chosen.hour} texts={texts} />}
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
        <Text>{intl.formatMessage({ id: "news.whoLearns" })}</Text>
        <Text>{intl.formatMessage({ id: "news.noted" })}</Text>
        {MESSAGES_OFFERED && <Text>{intl.formatMessage({ id: "messagePush.noted" })}</Text>}
      </Panel>
    </ActionScreen>
  );
}

/** The hour of the daily push, which the hub holds in UTC, by the clock of this device. */
function Hour({ api, hour, texts }: { api: AccountApi; hour: number; texts: PushTexts }) {
  const intl = useIntl();
  const { push } = storesFor(api);
  const [failed, setFailed] = useState<{ problem: Problem; wanted: number } | null>(null);
  const [saving, setSaving] = useState(false);
  const hours = hoursOfDay();
  const timeOf = (wanted: number) =>
    intl.formatTime(hours.find(({ utc }) => utc === wanted)?.at, { timeStyle: "short" });
  const choose = async (wanted: number) => {
    setSaving(true);
    setFailed(null);
    const answer = await push.chooseNews({ when: "daily", hour: wanted }, texts);
    setSaving(false);
    if (answer.ok) storesFor(api).announcer.say("news.hour", { time: timeOf(wanted) });
    else setFailed({ problem: answer.problem, wanted });
  };
  return (
    <Choice
      chosen={intl.formatMessage({ id: "news.hour" }, { time: timeOf(hour) })}
      change={intl.formatMessage({ id: "news.changeHour" })}
      choices={hours.map(({ utc }) => ({ key: `${utc}`, label: timeOf(utc) }))}
      editable={!saving}
      onChoose={(key) => void choose(Number(key))}
      testID="news-hours"
    >
      <Text tone="muted">{intl.formatMessage({ id: "news.clocks" })}</Text>
      {failed !== null && (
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
