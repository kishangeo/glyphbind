// Build step for the website (run by Vercel, see vercel.json; safe to run locally).
// 1. site/public/config.js: the GitHub repository whose releases the page offers and the
//    version in Cargo.toml. The repository is GLYPHBIND_REPO ("owner/name"), or the one Vercel
//    deploys from (VERCEL_GIT_REPO_OWNER / VERCEL_GIT_REPO_SLUG).
// 2. site/public/index.html: the version line under the download button and the "Release notes"
//    section, from CHANGELOG.md, written between their marker comments (so search engines see
//    them without JavaScript; running it again replaces them).
// Local preview: GLYPHBIND_REPO=owner/name node site/build.mjs, then serve site/public.
// Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..");
const env = process.env;
let repo = (env.GLYPHBIND_REPO || "").trim();
if (!repo && env.VERCEL_GIT_REPO_OWNER && env.VERCEL_GIT_REPO_SLUG) {
  repo = `${env.VERCEL_GIT_REPO_OWNER}/${env.VERCEL_GIT_REPO_SLUG}`;
}
if (repo && !/^[A-Za-z0-9-]+\/[A-Za-z0-9._-]+$/.test(repo)) {
  console.error(`GLYPHBIND_REPO must look like owner/name, got "${repo}"`);
  process.exit(1);
}
const read = (p) => {
  try {
    return readFileSync(join(root, p), "utf8").replace(/\r\n/g, "\n");
  } catch {
    return "";
  }
};
const version = (read("Cargo.toml").match(/^version\s*=\s*"([^"]+)"/m) || [])[1] || "";
writeFileSync(join(here, "public", "config.js"), `window.GLYPHBIND = ${JSON.stringify({ repo, version, built: new Date().toISOString().slice(0, 10) })};\n`);

// Release notes: "## X.Y.Z - YYYY-MM-DD" followed by "- " lines.
const releases = [];
for (const block of read("CHANGELOG.md").split(/^## /m).slice(1)) {
  const [head, ...rest] = block.split("\n");
  const m = head.match(/^(\d+\.\d+\.\d+)\s*-\s*(\d{4}-\d{2}-\d{2})/);
  if (!m) continue;
  const items = rest.filter((l) => l.startsWith("- ")).map((l) => l.slice(2).trim());
  releases.push({ version: m[1], date: m[2], items });
}
const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
// The **bold**, *slanted* and `code` of the change list.
const md = (s) => esc(s).split(/(`[^`]+`)/).map((t, i) => i % 2 ? `<code>${t.slice(1, -1)}</code>` : t.replace(/\*\*(.+?)\*\*/g, "<strong>$1</strong>").replace(/(^|[\s(])\*([^\s*][^*]*?)\*(?=[\s.,;:)]|$)/g, "$1<em>$2</em>")).join("");
const nice = (d) => new Date(d + "T00:00:00Z").toLocaleDateString("en-GB", { day: "numeric", month: "long", year: "numeric", timeZone: "UTC" });
const gh = repo ? `https://github.com/${repo}` : "";

let html = readFileSync(join(here, "public", "index.html"), "utf8");
const put = (name, inner) => {
  const re = new RegExp(`(<!-- ${name}:start[^>]*-->)[\\s\\S]*?(<!-- ${name}:end -->)`);
  if (!re.test(html)) throw new Error(`index.html has no ${name} markers`);
  html = html.replace(re, (_, a, b) => `${a}${inner}${b}`);
};
if (releases.length) {
  const r = releases[0];
  put("VERSION", `\n        <p class="version-line">Version ${esc(r.version)}, ${nice(r.date)}. <a href="#new">What's new</a></p>\n        `);
  const body = releases
    .map((r, i) => {
      const link = gh ? ` <a class="small" href="${gh}/releases/tag/v${esc(r.version)}">Downloads for ${esc(r.version)}</a>` : "";
      return `
      <article class="release${i === 0 ? " latest" : ""} reveal">
        <header><h3>${esc(r.version)}${i === 0 ? ' <span class="tag">Latest</span>' : ""}</h3><time datetime="${r.date}">${nice(r.date)}</time>${link}</header>
        <ul>${r.items.map((x) => `\n          <li>${md(x)}</li>`).join("")}
        </ul>
      </article>`;
    })
    .join("");
  put("RELEASES", `${body}\n      `);
}
if (version) html = html.replace(/"softwareVersion": "[^"]*"/, `"softwareVersion": "${version}"`);
writeFileSync(join(here, "public", "index.html"), html);
console.log(`Website: ${repo || "no repository (set GLYPHBIND_REPO)"}, version ${version}, ${releases.length} release(s) in the notes`);
