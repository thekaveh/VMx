// Gzip size (level 9) of each entry point, bundled and minified by esbuild with
// rxjs external, against size-budgets.json. Run `npm run build` first.
// `--update` writes each budget as gzip + 5 %, rounded up to the next 100 bytes.
import { readFileSync, writeFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { build } from "esbuild";

const CASES = {
  root: 'export * from "./dist/index.js";',
  notifications: 'export * from "./dist/notifications.js";',
  conformance: 'export * from "./dist/conformance.js";',
  testing: 'export * from "./dist/testing.js";',
  devtools: 'export * from "./dist/devtools.js";',
  "root-named": 'export { ComponentVMOf, MessageHub } from "./dist/index.js";',
};
const BUDGETS = new URL("../size-budgets.json", import.meta.url);

const measured = {};
for (const [name, contents] of Object.entries(CASES)) {
  const result = await build({
    stdin: { contents, resolveDir: process.cwd(), loader: "js" },
    bundle: true,
    minify: true,
    format: "esm",
    platform: "neutral",
    mainFields: ["module", "main"],
    external: ["rxjs", "rxjs/*"],
    write: false,
    logLevel: "error",
  });
  const code = result.outputFiles[0].contents;
  measured[name] = { minified: code.length, gzip: gzipSync(code, { level: 9 }).length };
  console.log(`${name}: ${measured[name].minified} bytes minified, ${measured[name].gzip} bytes gzip`);
}

if (process.argv.includes("--update")) {
  const budgets = Object.fromEntries(
    Object.entries(measured).map(([name, size]) => [name, Math.ceil((size.gzip * 1.05) / 100) * 100]),
  );
  writeFileSync(BUDGETS, `${JSON.stringify(budgets, null, 2)}\n`);
  console.log("size-budgets.json updated");
} else {
  const budgets = JSON.parse(readFileSync(BUDGETS, "utf8"));
  const over = Object.entries(measured).filter(
    ([name, size]) => !(typeof budgets[name] === "number" && size.gzip <= budgets[name]),
  );
  for (const [name, size] of over) {
    console.error(`${name}: ${size.gzip} bytes gzip; budget ${budgets[name] ?? "missing"}`);
  }
  if (over.length > 0) process.exit(1);
}
