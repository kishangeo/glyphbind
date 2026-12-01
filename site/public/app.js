// Glyphbind website: download links to the latest GitHub release, the right file for this
// computer, the screenshot viewer and the fade-in of sections.
// Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
(function () {
  "use strict";
  document.documentElement.classList.add("js");
  const cfg = window.GLYPHBIND || {};
  const repo = cfg.repo || "";
  const gh = "https://github.com/" + repo;
  const latest = (name) => gh + "/releases/latest/download/" + encodeURIComponent(name);

  // Downloads.
  if (!repo) document.getElementById("no-repo").hidden = false;
  document.querySelectorAll("[data-asset]").forEach((a) => {
    if (repo) a.href = latest(a.dataset.asset);
    else a.removeAttribute("href");
  });
  const links = { repo: gh, releases: gh + "/releases", license: gh + "/blob/main/LICENSE" };
  document.querySelectorAll("[data-link]").forEach((a) => {
    if (repo) a.href = links[a.dataset.link];
    else a.hidden = true;
  });

  async function detect() {
    const uad = navigator.userAgentData;
    const ua = navigator.userAgent || "";
    const platform = (uad && uad.platform) || navigator.platform || ua;
    let os = "";
    if (/android/i.test(ua) || /android/i.test(platform)) os = "android";
    else if (/win/i.test(platform)) os = "windows";
    else if (/mac/i.test(platform) && !/iphone|ipad/i.test(ua)) os = "mac";
    else if (/linux|x11/i.test(platform) && !/android/i.test(ua)) os = "linux";
    let arm = /aarch64|arm64/i.test(ua);
    if (uad && uad.getHighEntropyValues) {
      try {
        arm = (await uad.getHighEntropyValues(["architecture"])).architecture === "arm";
      } catch (e) {
        /* not available: keep the guess */
      }
    }
    return { os, arm };
  }
  const choices = {
    windows: [["Glyphbind-windows-x64-setup.exe", "Download for Windows"], ["Glyphbind-windows-arm64-setup.exe", "Download for Windows on ARM"]],
    mac: [["Glyphbind-macos-universal.dmg", "Download for macOS"], ["Glyphbind-macos-universal.dmg", "Download for macOS"]],
    linux: [["Glyphbind-linux-x86_64.AppImage", "Download for Linux"], ["Glyphbind-linux-aarch64.AppImage", "Download for Linux (ARM64)"]],
    android: [["Glyphbind-android.apk", "Download for Android"], ["Glyphbind-android.apk", "Download for Android"]],
  };
  detect().then(({ os, arm }) => {
    const note = document.getElementById("primary-note");
    const pick = choices[os];
    if (!pick || !repo) {
      note.textContent = "For Windows, macOS, Linux and Android.";
      return;
    }
    const [file, label] = pick[arm ? 1 : 0];
    const primary = document.getElementById("primary");
    primary.href = latest(file);
    primary.textContent = label;
    note.textContent = "Other systems and formats are under Download below.";
    const card = document.querySelector('.platform[data-os="' + os + '"]');
    if (card) card.classList.add("yours");
  });

  // Version of the latest release (GitHub's public API; the page works without it).
  const version = document.getElementById("version");
  if (cfg.version) version.textContent = "Version " + cfg.version + ".";
  if (repo) {
    fetch("https://api.github.com/repos/" + repo + "/releases/latest", { headers: { Accept: "application/vnd.github+json" } })
      .then((r) => (r.ok ? r.json() : null))
      .then((rel) => {
        if (!rel || !rel.tag_name) return;
        const date = rel.published_at ? new Date(rel.published_at).toLocaleDateString(undefined, { year: "numeric", month: "long", day: "numeric" }) : "";
        version.textContent = "Version " + rel.tag_name.replace(/^v/, "") + (date ? ", released " + date + "." : ".");
      })
      .catch(() => {});
  }
  if (cfg.commands) {
    document.querySelectorAll("#cli-count").forEach((el) => (el.textContent = cfg.commands + " commands"));
  }

  // Screenshot viewer.
  const viewer = document.getElementById("viewer");
  const vImg = document.getElementById("viewer-img");
  const vCap = document.getElementById("viewer-caption");
  document.querySelectorAll(".shot").forEach((b) => {
    b.addEventListener("click", () => {
      vImg.src = b.dataset.full;
      vImg.alt = b.querySelector("img").alt;
      vCap.textContent = b.dataset.caption || "";
      if (typeof viewer.showModal === "function") viewer.showModal();
      else window.open(b.dataset.full, "_blank", "noopener");
    });
  });
  viewer.addEventListener("click", (e) => {
    if (e.target === viewer) viewer.close();
  });

  // Fade sections in once, as they come into view.
  const items = document.querySelectorAll(".reveal");
  if ("IntersectionObserver" in window) {
    const io = new IntersectionObserver(
      (entries) => {
        entries.forEach((e) => {
          if (e.isIntersecting) {
            e.target.classList.add("in");
            io.unobserve(e.target);
          }
        });
      },
      { rootMargin: "0px 0px -8% 0px", threshold: 0.08 }
    );
    items.forEach((el) => io.observe(el));
  } else {
    items.forEach((el) => el.classList.add("in"));
  }
})();
