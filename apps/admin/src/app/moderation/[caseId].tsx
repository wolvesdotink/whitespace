// One case: its reports, its decision, and the post it names. Every string
// of the hub's answers is other people's words and, for an illegal report,
// a name and an email address: this screen shows them as plain text and
// keeps them in its own state only, which goes with the screen.

import { createApiClient } from "@whitespace/api-client";
import { loadCrypto, type PostRead, readPost } from "@whitespace/crypto";
import { Notice, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { router, useLocalSearchParams } from "expo-router";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useDevice } from "../../device/DeviceProvider";
import type { Hub } from "../../device/hub";
import { useText } from "../../i18n";
import { useQueue } from "../../moderation/queue";
import {
  type CaseView,
  type Decision,
  plain,
  postNotice,
  postParts,
  when,
  wordFor,
} from "../../moderation/words";
import { Heading } from "../../screens/Heading";
import { type Refusal, refusalOf } from "../../staff/refusal";

/** The screen of one case. Each case id gets a screen of its own, so nothing of one case shows under another's address. */
export default function Case() {
  const { caseId = "" } = useLocalSearchParams<{ caseId: string }>();
  return <CaseScreen key={caseId} caseId={caseId} />;
}

function CaseScreen({ caseId }: { caseId: string }) {
  const t = useText();
  const intl = useIntl();
  const { step } = useDevice();
  const { leave } = useQueue();
  const [read, setRead] = useState<CaseView | Refusal | null>(null);
  const [attempt, setAttempt] = useState(0);
  const client = step.kind === "signed_in" ? step.client : null;
  useEffect(() => leave(caseId), [leave, caseId]);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` starts a new read.
  useEffect(() => {
    if (client === null) return;
    const abort = new AbortController();
    setRead(null);
    void client.readCase(caseId, abort.signal).then((answer) => {
      if (!abort.signal.aborted) setRead(answer.ok ? answer.data : refusalOf(answer.error));
    });
    return () => abort.abort();
  }, [client, caseId, attempt]);
  if (step.kind !== "signed_in") return null;
  const back = (
    <View style={{ alignItems: "flex-start" }}>
      <PillButton
        role="link"
        href="/moderation"
        onPress={() => router.navigate("/moderation")}
        label={t("case.back")}
      />
    </View>
  );
  return (
    <>
      <Heading>{t("case.title")}</Heading>
      {back}
      {read === null && <Text>{t("loading")}</Text>}
      {typeof read === "string" && (
        <Notice
          text={t(read)}
          action={{ label: t("moderation.retry"), onPress: () => setAttempt(attempt + 1) }}
        />
      )}
      {read !== null && typeof read !== "string" && (
        <>
          <Text>
            {t(closed(read) ? "case.closed" : "case.open", {
              opened: when(intl, read.opened_at),
            })}
          </Text>
          <Text variant="title" level={2}>
            {t("case.reports")}
          </Text>
          {read.reports.map((report) => (
            <Panel key={report.report_id}>
              <Text>
                {t("case.report", {
                  received: when(intl, report.received_at),
                  category: word(t, "category", report.category),
                  ground: word(t, "ground", report.ground),
                })}
              </Text>
              <Quoted label={t("case.explanation")} text={report.explanation} />
              {report.contact != null && (
                <>
                  <Quoted label={t("case.name")} text={report.contact.name} />
                  <Quoted label={t("case.email")} text={report.contact.email} />
                </>
              )}
            </Panel>
          ))}
          {read.decision != null && <DecisionPanel decision={read.decision} />}
          <ReportedPost hub={step.hub} view={read} />
        </>
      )}
    </>
  );
}

/** Whether the case is closed. The state is read as a string, see `wordFor`. */
function closed(view: CaseView): boolean {
  const state: string = view.state;
  return state === "closed";
}

/** A closed-set value in words, or the value itself, shown as text, for one this version does not know. */
function word(
  t: ReturnType<typeof useText>,
  prefix: "category" | "ground" | "outcome",
  value: string,
): string {
  const id = wordFor(prefix, value);
  return id === null ? plain(value) : t(id);
}

/**
 * Text from the hub under a label of the app's own, so it cannot pose as
 * the app's words. React renders it as a text node, never as markup or a
 * link; `plain` shows its hidden characters; react-native-web sets the
 * element's direction to `auto`, which isolates it from the text around
 * it, and wraps a word longer than the line.
 */
function Quoted({ label, text }: { label: string; text: string }) {
  return (
    <View>
      <Text variant="caption" tone="muted">
        {label}
      </Text>
      <Text>{plain(text)}</Text>
    </View>
  );
}

function DecisionPanel({ decision }: { decision: Decision }) {
  const t = useText();
  const intl = useIntl();
  return (
    <>
      <Text variant="title" level={2}>
        {t("case.decision")}
      </Text>
      <Panel>
        <Text>{t("case.outcome", { outcome: word(t, "outcome", decision.outcome) })}</Text>
        {decision.ground != null && (
          <Text>{t("case.decision_ground", { ground: word(t, "ground", decision.ground) })}</Text>
        )}
        {decision.law != null && <Quoted label={t("case.law")} text={decision.law} />}
        {decision.rule != null && (
          <Text>{t("case.rule", { rule: word(t, "category", decision.rule) })}</Text>
        )}
        {decision.delist_media && <Text>{t("case.delist_media")}</Text>}
        <Quoted label={t("case.explanation")} text={decision.explanation} />
        <Text>
          {t("case.decided", { decided: when(intl, decision.decided_at), staff: decision.staff })}
        </Text>
      </Panel>
    </>
  );
}

/**
 * The post the case names, read through the public route, unsigned, and
 * verified as its author's. Images are counted, never fetched: the page's
 * policy allows no image.
 */
function ReportedPost({ hub, view }: { hub: Hub; view: CaseView }) {
  const t = useText();
  const theme = useTheme();
  const [post, setPost] = useState<PostRead | null>(null);
  const { post_id: postId, author } = view.content;
  useEffect(() => {
    const abort = new AbortController();
    const run = async (): Promise<PostRead> => {
      const crypto = await loadCrypto();
      const viewer = crypto.createViewerState(hub.rootKey);
      try {
        // The author's root key is cacheable for hours, and its address
        // names the author: the browser's HTTP cache must not keep it.
        const client = createApiClient({
          baseUrl: hub.baseUrl,
          fetch: (input, init) => fetch(input, { ...init, cache: "no-store" }),
        });
        return await readPost({ client, viewer, postId, author, signal: abort.signal });
      } finally {
        viewer.dispose();
      }
    };
    void run().then((read) => {
      if (!abort.signal.aborted) setPost(read);
    });
    return () => abort.abort();
  }, [hub, postId, author]);
  const notice = post === null ? null : postNotice(post, view.decision ?? null);
  const { texts, images, unsupported } = postParts(
    post?.kind === "verified" ? post.post.blocks : [],
  );
  return (
    <>
      <Text variant="title" level={2}>
        {t("case.post")}
      </Text>
      <Panel>
        <Text>{t("case.author", { author })}</Text>
        {post === null && <Text>{t("loading")}</Text>}
        {notice !== null && <Notice text={t(notice)} />}
        {texts.length > 0 && (
          <View>
            <Text variant="caption" tone="muted">
              {t("case.post_text")}
            </Text>
            <View testID="post-text" style={{ gap: theme.space.sm }}>
              {texts.map((text, index) => (
                // biome-ignore lint/suspicious/noArrayIndexKey: the blocks of a verified post never change order.
                <Text key={index}>{plain(text)}</Text>
              ))}
            </View>
          </View>
        )}
        {images > 0 && <Text>{t("case.post_images", { count: images })}</Text>}
        {unsupported > 0 && <Text>{t("case.post_unsupported", { count: unsupported })}</Text>}
      </Panel>
    </>
  );
}
