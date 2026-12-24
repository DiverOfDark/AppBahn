import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync, constants, gzipSync } from "node:zlib";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig, type Plugin } from "vite";

/**
 * The CEL engine's WebAssembly module, which the form evaluates `visibleWhen`
 * and `enabledWhen` with: `import url from "virtual:cel-wasm"` gives its
 * address. The file is the one APPBAHN_CEL_WASM names, built by
 * `cargo build --profile wasm -p appbahn-cel-wasm --target wasm32-unknown-unknown`
 * in backend/; a build without it fails, so no release ships a form that
 * cannot evaluate its hints.
 */
function celWasm(): Plugin {
  const id = "virtual:cel-wasm";
  const resolved = `\0${id}`;
  const path = process.env.APPBAHN_CEL_WASM;
  let serving = false;
  return {
    name: "cel-wasm",
    configResolved(config) {
      serving = config.command === "serve";
    },
    resolveId(source) {
      return source === id ? resolved : undefined;
    },
    load(loaded) {
      if (loaded !== resolved) return undefined;
      if (!path) {
        if (serving) return "export default '';";
        this.error(
          "APPBAHN_CEL_WASM names no file: build the CEL engine's module first (see vite.config.ts)",
        );
      }
      if (serving) return `export default ${JSON.stringify(`/@fs${path}`)};`;
      const ref = this.emitFile({
        type: "asset",
        name: "cel.wasm",
        source: readFileSync(path),
      });
      return `export default import.meta.ROLLUP_FILE_URL_${ref};`;
    },
  };
}

/**
 * Each text or WebAssembly file of the build, compressed beside it as
 * `<file>.br` and `<file>.gz`: the UI backend sends the smallest a browser
 * takes. A file under 1 KiB stays as it is.
 */
function precompress(): Plugin {
  return {
    name: "precompress",
    apply: "build",
    writeBundle(options, bundle) {
      const dir = options.dir ?? "dist";
      for (const file of Object.values(bundle)) {
        if (!/\.(html|js|css|wasm|svg|json)$/.test(file.fileName)) continue;
        const source = file.type === "chunk" ? file.code : file.source;
        const bytes = Buffer.from(source);
        if (bytes.length < 1024) continue;
        const path = join(dir, file.fileName);
        writeFileSync(
          `${path}.br`,
          brotliCompressSync(bytes, {
            params: {
              [constants.BROTLI_PARAM_QUALITY]: constants.BROTLI_MAX_QUALITY,
              [constants.BROTLI_PARAM_SIZE_HINT]: bytes.length,
            },
          }),
        );
        writeFileSync(`${path}.gz`, gzipSync(bytes, { level: 9 }));
      }
    },
  };
}

export default defineConfig({
  plugins: [svelte(), celWasm(), precompress()],
});
