// Every English message of the app, as a module that the web build loads alone.
import messages from "../messages/en.json";
import phone from "../messages/phone/en.json";
import start from "../messages/start/en.json";

export default { ...messages, ...phone, ...start };
