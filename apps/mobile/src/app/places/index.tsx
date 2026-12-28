import { AreasScreen } from "../../areas/AreasScreen";
import { ForAccount } from "../../components/ForAccount";

/** The countries that posts can be about, at `/places`. */
export default function PlacesRoute() {
  return <ForAccount>{(api) => <AreasScreen api={api} />}</ForAccount>;
}
