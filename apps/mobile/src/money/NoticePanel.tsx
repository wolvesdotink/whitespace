import { Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { useUnloadGuard } from "../compose/UnloadGuard";
import { FormButtons, Warning } from "../members/form";
import { type Change, ChangeNotice, useChange, useEntered } from "../members/useChange";
import { useConfirmation } from "../onboarding/Confirm";
import type { AccountApi, OwnProfile } from "../session/controller";
import { messageOf } from "../session/problems";
import { storesFor } from "../state/accountStores";

type Props = {
  api: AccountApi;
  own: OwnProfile;
  /** Reads the profile again. */
  again: () => Promise<unknown>;
};

/** Where a person writes, changes and removes the legal notice that their page shows. */
export function NoticePanel({ api, own, again }: Props) {
  const intl = useIntl();
  const change = useChange(() => void again());
  // The form takes the place of its button, as a question does.
  const { confirming: editing, ask, cancel, trigger } = useConfirmation();
  const notice = own.legal_notice ?? "";
  const removed = own.removed_fields.some(({ field }) => field === "legal_notice");
  const save = (typed: string) =>
    change.run(
      async () => {
        const saved = await api.saveProfile({ legal_notice: typed.trim() === "" ? null : typed });
        if (saved.ok) await again();
        return saved;
      },
      () => {
        cancel();
        storesFor(api).announcer.say("organisation.noticeSaved");
      },
    );
  return (
    <Panel gap="lg" testID="own-notice">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "organisation.notice" })}
      </Text>
      {removed && <Text>{intl.formatMessage({ id: "money.notice.removed" })}</Text>}
      {editing ? (
        <>
          <Warning testID="notice-warning" id="money.notice.shows" />
          <NoticeForm {...{ notice, change, cancel }} save={(typed) => void save(typed)} />
        </>
      ) : (
        <>
          <Text tone="muted">{intl.formatMessage({ id: "money.notice.what" })}</Text>
          {notice !== "" && <Text>{notice}</Text>}
          <PillButton
            ref={trigger}
            label={intl.formatMessage({
              id: notice === "" ? "organisation.setNotice" : "organisation.changeNotice",
            })}
            onPress={ask}
          />
        </>
      )}
    </Panel>
  );
}

function NoticeForm({
  notice,
  change,
  save,
  cancel,
}: {
  notice: string;
  change: Change;
  save: (typed: string) => void;
  cancel: () => void;
}) {
  const intl = useIntl();
  const [typed, setTyped] = useEntered(change, notice);
  const changed = typed !== notice;
  useUnloadGuard(changed);
  const problem = change.failed?.problem;
  const refused = problem?.kind === "field" ? messageOf(problem) : null;
  return (
    <>
      <TextField
        testID="own-notice-text"
        label={intl.formatMessage({ id: "organisation.notice" })}
        hint={intl.formatMessage({ id: "money.notice.hint" })}
        {...(refused !== null && { error: intl.formatMessage(refused, refused.values) })}
        value={typed}
        onChangeText={setTyped}
        disabled={change.busy}
        multiline
      />
      {refused === null && <ChangeNotice change={change} />}
      <FormButtons
        label={intl.formatMessage({ id: "organisation.saveNotice" })}
        send={() => save(typed)}
        change={change}
        cancel={cancel}
        ready={changed}
      />
    </>
  );
}
