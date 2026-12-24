import { Panel, Text } from "@whitespace/ui";
import { useMemo, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { Choice } from "../components/Choice";
import { HeldChoice, type HeldSetting } from "../components/HeldChoice";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { hoursOfDay, utcHourOf } from "./hours";
import { PushControl, usePushTexts } from "./PushControl";
import type { News, PushTexts } from "./push";

const EVENING = 18;

function setting(texts: PushTexts): HeldSetting<News["when"]> {
  const when = (answer: Outcome<News>): Outcome<News["when"]> =>
    answer.ok ? { ok: true, value: answer.value.when } : answer;
  return {
    choices: [
      { value: "off", label: "news.off", holds: "news.offNow" },
      { value: "as_it_happens", label: "news.asItHappens", holds: "news.asItHappensNow" },
      { value: "daily", label: "news.daily", holds: "news.dailyNow" },
    ],
    read: async (api) => when(await storesFor(api).push.readNews()),
    save: async (api, wanted) => {
      const news: News =
        wanted === "daily" ? { when: wanted, hour: utcHourOf(EVENING) } : { when: wanted };
      return when(await storesFor(api).push.chooseNews(news, texts));
    },
  };
}

/** Shows and changes when the account's devices tell of something new. */
export function NewsScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const leave = useLeave("/account");
  const { push } = storesFor(api);
  const texts = usePushTexts();
  const held = useMemo(() => setting(texts), [texts]);
  const { news } = useSnapshot(push);
  return (
    <ActionScreen testID="news" back={leave}>
      <Text variant="title" level={1}>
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
          setting={held}
          question="news.question"
          description={["news.sameText"]}
          testID="news-choice"
        />
        {news?.when === "daily" && <Hour api={api} hour={news.hour} texts={texts} />}
      </Panel>
      <Panel gap="lg">
        <Text>{intl.formatMessage({ id: "news.whoLearns" })}</Text>
        <Text>{intl.formatMessage({ id: "news.noted" })}</Text>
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
