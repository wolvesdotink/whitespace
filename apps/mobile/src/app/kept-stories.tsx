import { ForAccount } from "../components/ForAccount";
import { KeptStoriesScreen } from "../stories/KeptStories";

/** The person's own stories that this device keeps. The account screen leads here. */
export default function KeptStoriesRoute() {
  return <ForAccount>{(api) => <KeptStoriesScreen api={api} />}</ForAccount>;
}
