import { useIntl } from "react-intl";
import { MembershipsScreen } from "../members/MembershipsScreen";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { ROLE_WORDS } from "./roles";
import { NEW_ORGANISATION_PATH, organisationHref } from "./routes";

const WORDS = {
  title: "organisations.title",
  loading: "organisations.loading",
  empty: "organisations.what",
  rule: "organisations.rule",
  more: "organisations.more",
  loadingMore: "organisations.loadingMore",
  open: "organisations.open",
  create: "newOrganisation.title",
  joining: "organisations.joining",
} as const;

/** The organisations the account is a member of, and the invitations to others. */
export function OrganisationsScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  return (
    <MembershipsScreen
      api={api}
      requests={api.organisations}
      list={storesFor(api).organisations}
      testID="organisations"
      words={WORDS}
      roles={ROLE_WORDS}
      standing={({ role }) =>
        intl.formatMessage({ id: "organisations.ownRole" }, { role: ROLE_WORDS.name(role, intl) })
      }
      hrefOf={organisationHref}
      createHref={NEW_ORGANISATION_PATH}
    />
  );
}
