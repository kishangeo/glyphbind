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

  // Narrow screens: the menu button opens and closes the links; following one closes it.
  const menuBtn = document.querySelector(".menu-btn");
  const nav = document.getElementById("main-nav");
  if (menuBtn && nav) {
    const setMenu = (open) => {
      nav.classList.toggle("open", open);
      menuBtn.setAttribute("aria-expanded", String(open));
      menuBtn.textContent = open ? "Close" : "Menu";
    };
    menuBtn.addEventListener("click", () => setMenu(!nav.classList.contains("open")));
    nav.addEventListener("click", (e) => {
      if (e.target.tagName === "A" && nav.classList.contains("open")) setMenu(false);
    });
    // Escape closes the open menu and gives focus back to its button.
    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && nav.classList.contains("open")) {
        setMenu(false);
        menuBtn.focus();
      }
    });
  }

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
    note.textContent = (os === "android" ? "An APK from GitHub, not Google Play: Android asks once to allow installing it. First version, best on tablets. " : "") + "Other systems and formats are under Download below.";
    // This computer's card comes first, so on a phone it is not screens below the heading.
    const card = document.querySelector('.platform[data-os="' + os + '"]');
    if (card) {
      card.classList.add("yours");
      card.parentElement.prepend(card);
    }
  });

  // Release notes: the latest three; the older ones behind one button (they were about
  // 16 phone screens between the features and Download).
  const older = Array.from(document.querySelectorAll("#releases .release")).slice(3);
  if (older.length) {
    older.forEach((a) => (a.hidden = true));
    const more = document.createElement("button");
    more.type = "button";
    more.className = "btn btn-ghost";
    more.textContent = "Show " + older.length + " older releases";
    more.addEventListener("click", () => {
      older.forEach((a) => (a.hidden = false));
      more.remove();
    });
    document.getElementById("releases").append(more);
  }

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

  // Screenshot viewer: every app screenshot on the page opens large; arrows and keys go
  // through them in page order.
  const viewer = document.getElementById("viewer");
  const vImg = document.getElementById("viewer-img");
  const vCap = document.getElementById("viewer-caption");
  const vCount = document.getElementById("viewer-count");
  const shots = [];
  document.querySelectorAll(".hero-shot img, .cell img, .shot").forEach((el) => {
    const img = el.tagName === "IMG" ? el : el.querySelector("img");
    const src = new URL(el.dataset.full || img.getAttribute("src"), location.href).href;
    if (shots.some((s) => s.src === src)) {
      // The same picture twice on the page opens the same slide.
      const k = shots.findIndex((s) => s.src === src);
      bind(el, k);
      return;
    }
    shots.push({ src, alt: img.alt, caption: el.dataset.caption || img.alt });
    bind(el, shots.length - 1);
  });
  let at = 0;
  function bind(el, k) {
    el.classList.add("zoomable");
    if (el.tagName === "IMG") {
      el.tabIndex = 0;
      el.setAttribute("role", "button");
      el.addEventListener("keydown", (e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          show(k);
        }
      });
    }
    el.addEventListener("click", () => show(k));
  }
  function show(k) {
    at = (k + shots.length) % shots.length;
    const s = shots[at];
    vImg.src = s.src;
    vImg.alt = s.alt;
    vCap.textContent = s.caption;
    vCount.textContent = at + 1 + " / " + shots.length;
    if (!viewer.open) {
      if (typeof viewer.showModal === "function") {
        viewer.showModal();
        // An entry of its own, so the browser's Back closes the viewer.
        if (!(history.state && history.state.viewer)) history.pushState({ viewer: true }, "");
      } else window.open(s.src, "_blank", "noopener");
    }
  }
  // Closing with Close or Escape takes the entry away again (backPending: that Back is ours,
  // and if a shot was opened again before it arrived, the viewer keeps an entry).
  let backPending = false;
  window.addEventListener("popstate", () => {
    if (backPending) {
      backPending = false;
      if (viewer.open) history.pushState({ viewer: true }, "");
    } else if (viewer.open) viewer.close();
  });
  let closedAt = 0;
  viewer.addEventListener("close", () => {
    closedAt = Date.now();
    if (history.state && history.state.viewer) {
      backPending = true;
      history.back();
    }
  });
  // The second click of a double-click on Close must not reach the page behind. The dialog's
  // close event comes a moment after the click, so the click itself starts the guard too.
  viewer.querySelector(".close").addEventListener("click", () => (closedAt = Date.now()));
  document.addEventListener(
    "click",
    (e) => {
      if (Date.now() - closedAt < 400) {
        e.preventDefault();
        e.stopPropagation();
      }
    },
    true
  );
  document.getElementById("viewer-prev").addEventListener("click", () => show(at - 1));
  document.getElementById("viewer-next").addEventListener("click", () => show(at + 1));
  viewer.addEventListener("keydown", (e) => {
    if (e.key === "ArrowLeft") show(at - 1);
    if (e.key === "ArrowRight") show(at + 1);
  });
  viewer.addEventListener("click", (e) => {
    if (e.target === viewer) {
      closedAt = Date.now();
      viewer.close();
    }
  });
  // Swipe on touch screens.
  let x0 = null;
  viewer.addEventListener("touchstart", (e) => (x0 = e.touches[0].clientX), { passive: true });
  viewer.addEventListener("touchend", (e) => {
    if (x0 === null) return;
    const dx = e.changedTouches[0].clientX - x0;
    if (Math.abs(dx) > 50) show(at + (dx < 0 ? 1 : -1));
    x0 = null;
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
