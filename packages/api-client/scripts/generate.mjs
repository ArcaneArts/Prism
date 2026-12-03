import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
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

writeFileSync(openapiPath, openapiJson, "utf8");

execFileSync(
  "pnpm",
  ["exec", "openapi-typescript", openapiPath, "-o", outPath],
  { cwd: pkgRoot, stdio: "inherit" }
);

console.log(`Generated ${outPath} from ${openapiPath}`);
