// Builds the plugin SDK (@steambrew/sdk, LGPL-2.1) into a single file for Omnivapor.
// Two changes to the original:
// - After Steam's modules have been read, their internal names are added, which Omnivapor found through the
//   debug interface (window.__sidecarInternals).
// - injectFCTrampoline replaces createElement, jsx and jsxs for a moment while React sets up a component. It put
//   back the functions from the time it was set up and so removed every hook that plugins had added since.
//   Now it puts back the ones that were there right before.
import { build } from 'esbuild';
import { readFileSync, writeFileSync } from 'fs';
const g = { react: 'SP_REACT', 'react-dom': 'SP_REACTDOM', 'react/jsx-runtime': 'SP_JSX_FACTORY' };
const change = (path, pairs) => {
  let text = readFileSync(path, 'utf8');
  for (const [from, to] of pairs) {
    if (text.split(from).length !== 2) throw new Error(`${path} has changed: ${from}`);
    text = text.replace(from, () => to);
  }
  return { loader: 'ts', contents: text };
};
const r = await build({
  stdin: { contents: `import B from './src/index.ts'; window.__sidecarSdk = B;`, resolveDir: '.', loader: 'ts' },
  bundle: true, format: 'esm', minify: true, target: 'chrome120', write: false, legalComments: 'none', charset: 'ascii',
  define: { 'process.env.NODE_ENV': '"production"', 'process.env.MILLENNIUM_FRONTEND_LIB_VERSION': '"1.1.2"', 'process.env.MILLENNIUM_LOADER_BUILD_DATE': '"sidecar"' },
  plugins: [{ name: 'g', setup(b) {
    b.onLoad({ filter: /module-registry\.ts$/ }, (a) => {
      const before = '\tawait initEsmModuleCache();\n';
      return change(a.path, [[before, before + "\tfor (const [name, m] of Object.entries((window as any).__sidecarInternals ?? {})) modules.set(`${name}:intern`, m as Module);\n"]]);
    });
    b.onLoad({ filter: /react[\\/]fc\.ts$/ }, (a) => change(a.path, [
      ["\tconst oldJsxFns = Object.fromEntries(jsxKeys.map((k) => [k, window.SP_JSX_FACTORY?.[k]])) as Record<JsxFactoryKey, Function>;\n\tconst oldCreateElement = window.SP_REACT.createElement;\n",
        "\tlet restore: (() => void)[] = [];\n"],
      ["\t\t\t\t\tobj[k] = () => {\n",
        // If another component never got as far as removing its stub, don't take that for the real function.
        "\t\t\t\t\tconst before = obj[k].__sidecarBefore ?? obj[k];\n\t\t\t\t\trestore.push(() => (obj[k] = before));\n\t\t\t\t\tobj[k] = () => {\n"],
      ["\t\t\t\t\t\treturn Object.create(component.prototype);\n\t\t\t\t\t};\n",
        "\t\t\t\t\t\treturn Object.create(component.prototype);\n\t\t\t\t\t};\n\t\t\t\t\tobj[k].__sidecarBefore = before;\n"],
      ["\t\t\twindow.SP_REACT.createElement = oldCreateElement;\n\t\t\tif (patchJsx) for (const k of jsxKeys) window.SP_JSX_FACTORY[k] = oldJsxFns[k];\n",
        "\t\t\tfor (const put of restore) put();\n\t\t\trestore = [];\n"],
    ]));
    b.onResolve({ filter: /^react(-dom|\/jsx-runtime)?$/ }, (a) => ({ path: a.path, namespace: 'g' }));
    b.onLoad({ filter: /.*/, namespace: 'g' }, (a) => ({ contents: `module.exports = window.${g[a.path]};` }));
  } }],
});
writeFileSync('sdk.js', `/* @steambrew/sdk 1.1.2, modified for Omnivapor 2026-12-28 (build.mjs), LGPL-2.1-only, https://github.com/SteamClientHomebrew/Millennium/tree/97b5a33/src/typescript/sdk */\n(async () => {\n${r.outputFiles[0].text}})()`);
