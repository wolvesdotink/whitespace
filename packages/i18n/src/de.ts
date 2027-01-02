// Every German message of the app, as a module that the web build loads alone.
import messages from "../messages/de.json";
import phone from "../messages/phone/de.json";
import start from "../messages/start/de.json";

export default { ...messages, ...phone, ...start };
