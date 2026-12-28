import { useLocalSearchParams } from "expo-router";
import { organisationIn } from "../../collaborations/routes";
import { ForAccount } from "../../components/ForAccount";
import { MembersPostsScreen } from "../../projects/MembersPostsScreen";

/** The posts of a project that only its members read, at `/members-posts/<project id>`, or with `?organisation=` for that organisation. */
export default function MembersPostsRoute() {
  const params = useLocalSearchParams<{ project: string; organisation?: string }>();
  const { project } = params;
  const organisation = organisationIn(params);
  const id = Array.isArray(project) ? (project[0] ?? "") : project;
  return (
    <ForAccount>
      {(api) => (
        <MembersPostsScreen
          key={`${id}/${organisation}`}
          api={api}
          id={id}
          organisation={organisation}
        />
      )}
    </ForAccount>
  );
}
