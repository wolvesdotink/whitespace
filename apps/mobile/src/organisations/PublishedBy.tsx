import { Text } from "@whitespace/ui";
import { useCallback } from "react";
import { useIntl } from "react-intl";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import type { AccountApi, Outcome, Published } from "../session/controller";
import { type Byline, readByline } from "../state/accountStores";
import { ForMembers } from "./ForMembers";

const WORDS = {
  title: "publishedBy.title",
  loading: "publishedBy.loading",
  gone: "publishedBy.gone",
  whom: "publishedBy.whom",
} as const;

/** Who published a post or a story in the voice of an organisation, for its owners and admins. */
export function PublishedBy({
  api,
  what,
  id,
  organisation,
}: {
  api: AccountApi;
  what: Published;
  id: string;
  organisation: string;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const read = useCallback(async (): Promise<Outcome<Member | null>> => {
    const answer = await api.readPublisher(what, id, organisation);
    if (!answer.ok) return answer;
    if (answer.value === null) return { ok: true, value: null };
    const { account } = answer.value;
    if (account === null) return { ok: true, value: { account, byline: { kind: "none" } } };
    const byline = await readByline(api, account);
    return byline.ok ? { ok: true, value: { account, byline: byline.value } } : byline;
  }, [api, what, id, organisation]);
  return (
    <ForMembers testID="published-by" words={WORDS} read={read}>
      {({ account, byline }) =>
        account === null ? (
          <Text variant="label" aria-live="polite">
            {intl.formatMessage({ id: "publishedBy.deleted" })}
          </Text>
        ) : (
          <BylineView
            byline={bylineOf(byline, intl, (handle) => linkTo(pageHref(handle, account)))}
          />
        )
      }
    </ForMembers>
  );
}

/** The member, or `null` for one whose account is deleted. */
type Member = { readonly account: string | null; readonly byline: Byline };
