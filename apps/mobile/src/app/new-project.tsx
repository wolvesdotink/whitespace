import { useLocalSearchParams } from "expo-router";
import { organisationIn } from "../collaborations/routes";
import { ForAccount } from "../components/ForAccount";
import { NewProjectScreen } from "../projects/NewProjectScreen";

/** The form that makes a project, at `/new-project`, or with `?organisation=` for that organisation. */
export default function NewProjectRoute() {
  const organisation = organisationIn(useLocalSearchParams<{ organisation?: string }>());
  return (
    <ForAccount>
      {(api) => <NewProjectScreen key={organisation} api={api} organisation={organisation} />}
    </ForAccount>
  );
}
