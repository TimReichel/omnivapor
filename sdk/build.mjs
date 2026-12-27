// Builds the plugin SDK (@steambrew/sdk, LGPL-2.1) into a single file for Omnivapor.
// Only change to the original: after Steam's modules have been read, their internal names are added,
// which Omnivapor found through the debug interface (window.__sidecarInternals).
import { build } from 'esbuild';
import { readFileSync, writeFileSync } from 'fs';
const g = { react: 'SP_REACT', 'react-dom': 'SP_REACTDOM', 'react/jsx-runtime': 'SP_JSX_FACTORY' };
const r = await build({
  stdin: { contents: `import B from './src/index.ts'; window.__sidecarSdk = B;`, resolveDir: '.', loader: 'ts' },
  bundle: true, format: 'esm', minify: true, target: 'chrome120', write: false, legalComments: 'none', charset: 'ascii',
  define: { 'process.env.NODE_ENV': '"production"', 'process.env.MILLENNIUM_FRONTEND_LIB_VERSION': '"1.1.2"', 'process.env.MILLENNIUM_LOADER_BUILD_DATE': '"sidecar"' },
  plugins: [{ name: 'g', setup(b) {
    b.onLoad({ filter: /module-registry\.ts$/ }, (a) => {
      const before = '\tawait initEsmModuleCache();\n';
      const text = readFileSync(a.path, 'utf8');
      if (text.split(before).length !== 2) throw new Error('module-registry.ts has changed');
      return { loader: 'ts', contents: text.replace(before, before + "\tfor (const [name, m] of Object.entries((window as any).__sidecarInternals ?? {})) modules.set(`${name}:intern`, m as Module);\n") };
    });
    b.onResolve({ filter: /^react(-dom|\/jsx-runtime)?$/ }, (a) => ({ path: a.path, namespace: 'g' }));
    b.onLoad({ filter: /.*/, namespace: 'g' }, (a) => ({ contents: `module.exports = window.${g[a.path]};` }));
  } }],
});
writeFileSync('sdk.js', `/* @steambrew/sdk 1.1.2, modified for Omnivapor 2026-12-22 (build.mjs), LGPL-2.1-only, https://github.com/SteamClientHomebrew/Millennium/tree/97b5a33/src/typescript/sdk */\n(async () => {\n${r.outputFiles[0].text}})()`);
