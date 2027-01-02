// The app's entry. The order counts: the router reads the page's address as
// soon as it is imported, and the token of a stop link must be out of it by then.
// What the web app loads next is on its way while the rest starts.
import "./src/stop/token";
import "./src/ahead";
import "expo-router/entry";
