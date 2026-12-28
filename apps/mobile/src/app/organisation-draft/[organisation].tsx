import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { pageIdOf } from "../../members/api";
import { SharedDraftScreen } from "../../organisations/SharedDraftsScreen";

/** One draft that the members of an organisation share, at `/organisation-draft/<organisation id>?draft=<draft id>`. */
export default function OrganisationDraftRoute() {
  const params = useLocalSearchParams<{ organisation: string; draft?: string }>();
  const organisation = pageIdOf(params.organisation) ?? "";
  const draft = pageIdOf(params.draft) ?? "";
  return (
    <ForAccount>
      {(api) => (
        <SharedDraftScreen
          key={`${organisation}/${draft}`}
          api={api}
          organisation={organisation}
          id={draft}
        />
      )}
    </ForAccount>
  );
}
