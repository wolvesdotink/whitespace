import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { OrganisationProjects } from "../../projects/OrganisationProjects";

/** The projects of an organisation, at `/organisation-projects/<organisation id>`. */
export default function OrganisationProjectsRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  return (
    <ForAccount>
      {(api) => <OrganisationProjects key={id} api={api} organisation={id} />}
    </ForAccount>
  );
}
