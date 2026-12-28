/**
 * Where the website of an organisation shows the code of a main key that takes
 * the place of a lost one, as the hub looks for it (section 20.6 of the
 * identity protocol). `website` is `https://` and a host.
 */
export const mainKeyPlaces = (website: string) => ({
  file: `${website}/.well-known/whitespace-root-key.txt`,
  record: `_whitespace-root-key.${website.slice("https://".length)}`,
});
