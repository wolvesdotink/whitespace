// CommonJS, because Node's ES modules, Jest and Playwright agree on no other
// way to say where a file of this package lies.

const { readFileSync } = require("node:fs");
const { join } = require("node:path");

module.exports = (name) => readFileSync(join(__dirname, "generated", name));
