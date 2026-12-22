import { CreateScreen } from "../members/CreateScreen";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { organisationHref } from "./routes";

const WORDS = {
  title: "newOrganisation.title",
  intro: "newOrganisation.intro",
  create: "newOrganisation.create",
  lost: "newOrganisation.lost",
} as const;

/** The form that makes an organisation. */
export function NewOrganisationScreen({ api }: { api: AccountApi }) {
  return (
    <CreateScreen
      api={api}
      kind="organisation"
      words={WORDS}
      requests={api.organisations}
      list={storesFor(api).organisations}
      hrefOf={organisationHref}
    />
  );
}
