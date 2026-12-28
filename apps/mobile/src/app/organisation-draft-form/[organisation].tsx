import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { pageIdOf } from "../../members/api";
import { SharedDraftForm } from "../../organisations/SharedDraftForm";

/** The form of a draft that the members of an organisation share, new without `?draft=`. */
export default function OrganisationDraftFormRoute() {
  const params = useLocalSearchParams<{ organisation: string; draft?: string }>();
  const organisation = pageIdOf(params.organisation) ?? "";
  const draft = pageIdOf(params.draft) ?? null;
  return (
    <ForAccount>
      {(api) => (
        <SharedDraftForm
          key={`${organisation}/${draft}`}
          api={api}
          organisation={organisation}
          id={draft}
        />
      )}
    </ForAccount>
  );
}
