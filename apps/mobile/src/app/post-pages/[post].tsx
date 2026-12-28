import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { pageIdOf } from "../../members/api";
import { PostPlacesScreen } from "../../places/PostPlacesScreen";

/**
 * Where one of the account's own posts shows, at `/post-pages/<post id>`, or
 * with `?organisation=<id>` one in its voice, for whoever decides that there.
 */
export default function PostPagesRoute() {
  const params = useLocalSearchParams<{ post: string; organisation?: string }>();
  const id = Array.isArray(params.post) ? (params.post[0] ?? "") : params.post;
  const organisation = pageIdOf(params.organisation);
  return (
    <ForAccount>
      {(api) => (
        <PostPlacesScreen
          key={`${organisation}/${id}`}
          api={api}
          id={id}
          organisation={organisation}
        />
      )}
    </ForAccount>
  );
}
