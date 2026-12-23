import { ForAccount } from "../components/ForAccount";
import { ConversationsScreen } from "../messages/ConversationsScreen";

/** The account's conversations, at an address no hub route begins with. */
export default function MessagesRoute() {
  return <ForAccount>{(api) => <ConversationsScreen api={api} />}</ForAccount>;
}
