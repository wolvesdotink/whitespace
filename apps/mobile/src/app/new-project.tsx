import { ForAccount } from "../components/ForAccount";
import { NewProjectScreen } from "../projects/NewProjectScreen";

/** The form that makes a project. */
export default function NewProjectRoute() {
  return <ForAccount>{(api) => <NewProjectScreen api={api} />}</ForAccount>;
}
