import { useLocalSearchParams } from "expo-router";
import { ForAccount } from "../../components/ForAccount";
import { PostPlacesScreen } from "../../places/PostPlacesScreen";

/** Where one of the account's own posts shows, at `/post-pages/<post id>`. */
export default function PostPagesRoute() {
  const { post } = useLocalSearchParams<{ post: string }>();
  const id = Array.isArray(post) ? (post[0] ?? "") : post;
  return <ForAccount>{(api) => <PostPlacesScreen key={id} api={api} id={id} />}</ForAccount>;
}
