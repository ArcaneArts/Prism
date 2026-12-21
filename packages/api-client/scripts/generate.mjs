import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { resolve, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const pkgRoot = resolve(__dirname, "..");
const repoRoot = resolve(pkgRoot, "../..");
const openapiPath = resolve(pkgRoot, "openapi.json");
const outPath = resolve(pkgRoot, "src/generated.ts");

const openapiJson = execFileSync(
  "cargo",
  ["run", "--quiet", "-p", "prism-protocol", "--bin", "export_openapi"],
  { cwd: repoRoot, encoding: "utf8" }
);

const typescript = execFileSync(
  "pnpm",
  ["exec", "openapi-typescript"],
  { cwd: pkgRoot, input: openapiJson, encoding: "utf8" }
);

if (process.argv.includes("--check")) {
  for (const [path, expected] of [[openapiPath, openapiJson], [outPath, typescript]]) {
    if (readFileSync(path, "utf8") !== expected) {
      console.error(`${path} is out of date. Run pnpm generate:api.`);
      process.exitCode = 1;
    }
  }
} else {
  writeFileSync(openapiPath, openapiJson, "utf8");
  writeFileSync(outPath, typescript, "utf8");
  console.log(`Generated ${outPath} from ${openapiPath}`);
}
