// Build step for the download website (run by Vercel, see vercel.json).
// Writes site/public/config.js with the GitHub repository whose releases the page offers and
// the version in Cargo.toml. The repository is, in order: GLYPHBIND_REPO ("owner/name"), or the
// repository Vercel deploys from (VERCEL_GIT_REPO_OWNER / VERCEL_GIT_REPO_SLUG).
// Local preview: GLYPHBIND_REPO=owner/name node site/build.mjs, then serve site/public.
// Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const env = process.env;
let repo = (env.GLYPHBIND_REPO || "").trim();
if (!repo && env.VERCEL_GIT_REPO_OWNER && env.VERCEL_GIT_REPO_SLUG) {
  repo = `${env.VERCEL_GIT_REPO_OWNER}/${env.VERCEL_GIT_REPO_SLUG}`;
}
if (repo && !/^[A-Za-z0-9-]+\/[A-Za-z0-9._-]+$/.test(repo)) {
  console.error(`GLYPHBIND_REPO must look like owner/name, got "${repo}"`);
  process.exit(1);
}
let version = "";
try {
  const toml = readFileSync(join(here, "..", "Cargo.toml"), "utf8");
  version = (toml.match(/^version\s*=\s*"([^"]+)"/m) || [])[1] || "";
} catch {
  // Cargo.toml is optional here: the page also asks GitHub for the latest release.
}
const config = { repo, version, built: new Date().toISOString().slice(0, 10) };
writeFileSync(join(here, "public", "config.js"), `window.GLYPHBIND = ${JSON.stringify(config)};\n`);
console.log(repo ? `Download page for ${repo} (version ${version || "from GitHub"})` : "No repository known: set GLYPHBIND_REPO=owner/name in the Vercel project settings");
