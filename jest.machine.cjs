// What every Jest config of this repository takes, so that the tests of
// several checkouts fit into the memory of one machine. The apps' and the
// packages' jest.config files spread it.

const { homedir } = require("node:os");
const { join } = require("node:path");

const { CI, XDG_CACHE_HOME } = process.env;
const ci = CI !== undefined && CI !== "";

/** For the config as a whole: Jest reads these beside `projects`, not inside one. */
const run = {
  // Jest's own default is a worker for each thread but one, in each of the
  // packages that `pnpm test` runs side by side. A machine of CI runs nothing else.
  ...(!ci && { maxWorkers: 3 }),
};

/** For each project, or for a config without projects. */
const project = {
  // Jest's own default is the folder for temporary files, which lies in
  // memory on many Linux systems: 1.8 GB on ours.
  ...(!ci && {
    cacheDirectory: join(XDG_CACHE_HOME || join(homedir(), ".cache"), "whitespace/jest"),
  }),
};

module.exports = { run, project };
