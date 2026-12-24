import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { OrganisationPosts } from "../../organisations/OrganisationPosts";

/** All posts of an organisation, for its members, at `/organisation-posts/<organisation id>`. */
export default function OrganisationPostsRoute() {
  const { organisation } = useLocalSearchParams<{ organisation: string }>();
  const id = Array.isArray(organisation) ? (organisation[0] ?? "") : organisation;
  return (
    <ForAccount>{(api) => <OrganisationPosts key={id} api={api} organisation={id} />}</ForAccount>
  );
}
