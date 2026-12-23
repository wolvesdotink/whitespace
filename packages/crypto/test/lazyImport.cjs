// Babel leaves `import()` as it is, which Jest cannot run in CommonJS.
module.exports = ({ template }) => ({
  visitor: {
    Import({ parentPath: call }) {
      const [file] = call.node.arguments;
      call.replaceWith(template.expression.ast`Promise.resolve().then(() => require(${file}))`);
    },
  },
});
