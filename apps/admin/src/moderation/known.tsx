// What a list of known pictures says of a case, and the form with which an owner
// lets the author read the removal of one before its time.

import type { StaffClient } from "@whitespace/crypto";
import { Panel, Text } from "@whitespace/ui";
import { useText } from "../i18n";
import { sentWith } from "./decision";
import { SendControls, useSending } from "./form";
import { type CaseView, closed, kindOf, plain } from "./words";

/** The pictures of `view` that a list knows, in the list's own words. */
export function KnownImages({ view }: { view: CaseView }) {
  const t = useText();
  const known = view.known_images ?? [];
  if (known.length === 0) return null;
  const kind = kindOf(view.content) ?? "other";
  return (
    <>
      <Text variant="title" level={2}>
        {t("case.known")}
      </Text>
      <Panel>
        <Text>{t("case.known_intro", { count: known.length })}</Text>
        {!closed(view) && <Text>{t("case.known_waits", { kind })}</Text>}
        {known.map(({ content_id, list, category, exact }) => (
          <Text key={content_id}>
            {t("case.known_row", {
              list: plain(list),
              category: plain(category),
              exact: exact ? "yes" : "no",
            })}
          </Text>
        ))}
      </Panel>
    </>
  );
}

export function NoticeForm({
  client,
  caseId,
  takenBack,
  onTold,
}: {
  client: StaffClient;
  caseId: string;
  /** Whether staff took the decision back, which its author then reads with it. */
  takenBack: boolean;
  onTold: () => void;
}) {
  const t = useText();
  const sending = useSending(
    (id: string, signal) => client.tellAuthor(id, signal),
    (error) => sentWith<never>(error, () => null),
    // The hub answers a repeat as the first, and names no field.
    { done: onTold, first: () => undefined, field: () => undefined },
  );
  return (
    <Panel gap="lg">
      <Text variant="title" level={3}>
        {t("notice.title")}
      </Text>
      <Text>{t("notice.when")}</Text>
      <SendControls
        sending={sending}
        question={() => t("notice.question", { takenBack: takenBack ? "yes" : "no" })}
        words={{
          submit: "notice.title",
          confirm: "notice.confirm",
          sending: "notice.sending",
          lost: "notice.lost",
        }}
        values={{}}
        onSubmit={() => sending.ask(caseId)}
      />
    </Panel>
  );
}
