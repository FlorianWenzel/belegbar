// Download-Seite: liest das neueste Release von GitHub und listet die Dateien nach Plattform.
// Sprache nach dem lang-Attribut der Seite: Deutsch bei "de", sonst Englisch.
// Kein Framework, keine Abhängigkeiten. Daten aus der API werden nur als Text eingesetzt.
//
// Zum Testen: download.html?api=<relativer Pfad zu einer JSON-Datei auf derselben Origin>,
// z. B. ?api=test/release.json. Andere Origins werden ignoriert.
(function () {
  "use strict";

  var REPO = "FlorianWenzel/belegbar";
  // Liste statt releases/latest: latest überspringt Vorabversionen
  var API = "https://api.github.com/repos/" + REPO + "/releases?per_page=10";
  var RELEASES = "https://github.com/" + REPO + "/releases";

  var box = document.getElementById("release");
  if (!box) return;

  // ── Texte ────────────────────────────────────────────────────────────
  var TEXTS = {
    en: {
      locale: "en-GB",
      loading: "Loading information about the latest release …",
      noneTitle: "No release published yet.",
      noneText: "There are no ready-made packages yet.",
      errorTitle: "The release information could not be loaded.",
      errorText: "GitHub is currently unreachable, or the request limit has been reached.",
      allBefore: " You will find all releases at ",
      buildBefore: ". In the meantime, you can ",
      buildLink: "build Belegbar from source",
      buildAfter: ".",
      cli: "Command line – ",
      desktop: "Desktop app",
      android: "Android app (APK)",
      other: "Other files",
      pending: "in progress",
      notInRelease: "Not in this release yet.",
      yours: "Your system",
      version: "Version ",
      published: "published on ",
      prerelease: "Preview",
      mismatch: "Warning: SHA256SUMS and the checksum from GitHub do not match – do not use this file, and please report it.",
      noFiles: "This release does not contain any files yet.",
      noSums: "No SHA-256 checksums are available for this release.",
      older: "Older versions and release notes: ",
      olderLink: "all releases on GitHub"
    },
    de: {
      locale: "de-DE",
      loading: "Lade Informationen zum neuesten Release …",
      noneTitle: "Noch kein Release veröffentlicht.",
      noneText: "Fertige Pakete gibt es noch nicht.",
      errorTitle: "Die Release-Informationen konnten nicht geladen werden.",
      errorText: "GitHub ist gerade nicht erreichbar oder das Abfragelimit ist erreicht.",
      allBefore: " Alle Veröffentlichungen finden Sie auf ",
      buildBefore: ". Bis dahin können Sie Belegbar ",
      buildLink: "aus dem Quellcode bauen",
      buildAfter: ".",
      cli: "Kommandozeile – ",
      desktop: "Desktop-App",
      android: "Android-App (APK)",
      other: "Weitere Dateien",
      pending: "in Arbeit",
      notInRelease: "Noch nicht in diesem Release.",
      yours: "Ihr System",
      version: "Version ",
      published: "veröffentlicht am ",
      prerelease: "Vorabversion",
      mismatch: "Achtung: SHA256SUMS und GitHub-Angabe weichen voneinander ab – Datei nicht verwenden und bitte melden.",
      noFiles: "Dieses Release enthält noch keine Dateien.",
      noSums: "Für dieses Release liegen keine SHA-256-Prüfsummen vor.",
      older: "Ältere Versionen und Versionshinweise: ",
      olderLink: "alle Releases auf GitHub"
    }
  };
  var T = /^de\b/i.test(document.documentElement.lang) ? TEXTS.de : TEXTS.en;

  // ── Test-Override (?api=) nur für dieselbe Origin ─────────────────────
  var testMode = false;
  var apiUrl = API;
  try {
    var param = new URLSearchParams(location.search).get("api");
    if (param) {
      var u = new URL(param, location.href);
      if (u.origin === location.origin) {
        apiUrl = u.href;
        testMode = true;
      }
    }
  } catch (e) { /* ungültig: Standard verwenden */ }

  // ── Hilfsfunktionen ──────────────────────────────────────────────────
  function el(tag, attrs, children) {
    var n = document.createElement(tag);
    if (attrs) {
      for (var k in attrs) {
        if (k === "text") n.textContent = attrs[k];
        else if (k === "class") n.className = attrs[k];
        else n.setAttribute(k, attrs[k]);
      }
    }
    (children || []).forEach(function (c) {
      if (c == null) return;
      n.appendChild(typeof c === "string" ? document.createTextNode(c) : c);
    });
    return n;
  }

  function link(href, text) {
    return el("a", { href: href, text: text });
  }

  // Nur Links zu GitHub (im Testmodus auch zur eigenen Origin) werden übernommen.
  function safeUrl(s) {
    if (typeof s !== "string" || !s) return null;
    try {
      var u = new URL(s, location.href);
      if (u.protocol === "https:" && (u.hostname === "github.com" || u.hostname.endsWith(".githubusercontent.com") || u.hostname === "api.github.com")) return u.href;
      if (testMode && u.origin === location.origin) return u.href;
    } catch (e) { /* ignorieren */ }
    return null;
  }

  function size(bytes) {
    if (typeof bytes !== "number" || !isFinite(bytes)) return "";
    var units = ["B", "KB", "MB", "GB"];
    var i = 0;
    var v = bytes;
    while (v >= 1000 && i < units.length - 1) { v /= 1000; i++; }
    return v.toLocaleString(T.locale, { maximumFractionDigits: i === 0 ? 0 : 1 }) + " " + units[i];
  }

  function date(s) {
    var d = new Date(s);
    if (isNaN(d.getTime())) return "";
    return d.toLocaleDateString(T.locale, { year: "numeric", month: "long", day: "numeric" });
  }

  function setStatus(children) {
    box.textContent = "";
    box.appendChild(el("div", { class: "status-box" }, children));
  }

  function fallback(title, text) {
    setStatus([
      el("p", {}, [el("strong", { text: title })]),
      el("p", {}, [text + T.allBefore, link(RELEASES, "github.com/" + REPO + "/releases"), T.buildBefore, link("#quellcode", T.buildLink), T.buildAfter])
    ]);
  }

  // ── Einordnung der Dateien ───────────────────────────────────────────
  function osOf(name) {
    var n = name.toLowerCase();
    if (/apple|darwin|macos|\.dmg$|\.app\.tar\.gz$/.test(n)) return "macOS";
    if (/windows|win64|win32|\.msi$|\.exe$/.test(n)) return "Windows";
    if (/linux|\.appimage$|\.deb$|\.rpm$/.test(n)) return "Linux";
    return null;
  }

  function classify(name) {
    var n = name.toLowerCase();
    if (/\.(sig|asc|minisig|sha256)$/.test(n) || /^sha256sums/.test(n)) return { group: "other" };
    if (/\.(apk|aab)$/.test(n)) return { group: "android" };
    if (/\.(dmg|msi|appimage|deb|rpm)$/.test(n) || /setup\.exe$/.test(n) || /\.app\.tar\.gz$/.test(n)) return { group: "desktop", os: osOf(n) };
    var os = osOf(n);
    if (os && /\.(tar\.gz|tgz|tar\.xz|zip|exe)$/.test(n)) return { group: "cli", os: os };
    return { group: "other" };
  }

  function userOs() {
    var p = ((navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || navigator.userAgent || "").toLowerCase();
    var ua = (navigator.userAgent || "").toLowerCase();
    if (ua.indexOf("android") >= 0) return "Android";
    if (p.indexOf("mac") >= 0) return "macOS";
    if (p.indexOf("win") >= 0) return "Windows";
    if (p.indexOf("linux") >= 0) return "Linux";
    return null;
  }

  // ── Prüfsummen ───────────────────────────────────────────────────────
  function parseSums(text) {
    var map = {};
    text.split(/\r?\n/).forEach(function (line) {
      var m = /^([0-9a-fA-F]{64})\s+\*?(.+?)\s*$/.exec(line);
      if (m) map[m[2].replace(/^\.\//, "")] = m[1].toLowerCase();
    });
    return map;
  }

  // GitHub liefert Release-Dateien nicht überall mit CORS aus; daher mehrere Versuche.
  function loadSums(asset) {
    var tries = [];
    if (asset.url && /^https:\/\/api\.github\.com\//.test(asset.url)) {
      tries.push(function () { return fetch(asset.url, { headers: { Accept: "application/octet-stream" } }); });
    }
    var direct = safeUrl(asset.browser_download_url);
    if (direct) tries.push(function () { return fetch(direct); });
    var i = 0;
    function next() {
      if (i >= tries.length) return Promise.resolve(null);
      return tries[i++]().then(function (r) {
        if (!r.ok) throw new Error(String(r.status));
        return r.text();
      }).then(parseSums).catch(next);
    }
    return next();
  }

  // ── Darstellung ──────────────────────────────────────────────────────
  var GROUPS = [
    { key: "cli", os: "macOS", title: T.cli + "macOS" },
    { key: "cli", os: "Linux", title: T.cli + "Linux" },
    { key: "cli", os: "Windows", title: T.cli + "Windows" },
    { key: "desktop", title: T.desktop, pending: T.pending },
    { key: "android", title: T.android, pending: T.pending },
    { key: "other", title: T.other }
  ];

  function assetItem(a, sums) {
    var href = safeUrl(a.browser_download_url);
    var name = String(a.name || "");
    var info = [size(a.size)];
    var digest = typeof a.digest === "string" && /^sha256:[0-9a-f]{64}$/i.test(a.digest) ? a.digest.slice(7).toLowerCase() : null;
    var fromSums = sums && sums[name];
    var hash = fromSums || digest;
    var children = [
      href ? el("a", { class: "asset-name", href: href, text: name }) : el("span", { class: "asset-name", text: name }),
      " ",
      el("span", { class: "asset-info", text: "(" + info.filter(Boolean).join(", ") + ")" })
    ];
    if (hash) {
      children.push(el("span", { class: "hash" }, ["SHA-256: " + hash]));
    }
    if (fromSums && digest && fromSums !== digest) {
      children.push(el("strong", { class: "hash", text: T.mismatch }));
    }
    return el("li", {}, children);
  }

  function render(rel, sums) {
    var assets = Array.isArray(rel.assets) ? rel.assets : [];
    var mine = userOs();
    var out = [];

    var relUrl = safeUrl(rel.html_url) || RELEASES;
    var title = String(rel.name || rel.tag_name || "Release");
    var meta = [];
    if (rel.tag_name) meta.push(T.version + rel.tag_name);
    if (rel.published_at) meta.push(T.published + date(rel.published_at));
    var h = el("h3", {}, [link(relUrl, title)]);
    if (rel.prerelease) h.appendChild(el("span", { class: "badge", text: T.prerelease }));
    out.push(h);
    if (meta.length) out.push(el("p", { class: "release-meta", text: meta.join(" · ") }));

    var buckets = GROUPS.map(function () { return []; });
    assets.forEach(function (a) {
      if (!a || typeof a.name !== "string") return;
      var c = classify(a.name);
      for (var i = 0; i < GROUPS.length; i++) {
        var g = GROUPS[i];
        if (g.key === c.group && (!g.os || g.os === c.os)) { buckets[i].push(a); return; }
      }
      buckets[GROUPS.length - 1].push(a); // CLI ohne erkanntes System → Weitere
    });

    GROUPS.forEach(function (g, i) {
      var list = buckets[i];
      var yours = (g.os && g.os === mine) || (g.key === "android" && mine === "Android") ||
        (g.key === "desktop" && list.some(function (a) { return osOf(a.name) === mine; }));
      if (!list.length) {
        if (g.pending) {
          out.push(el("div", { class: "platform" }, [
            el("h3", {}, [g.title + " ", el("span", { class: "badge", text: g.pending })]),
            el("p", { class: "muted", text: T.notInRelease })
          ]));
        }
        return;
      }
      var head = el("h3", {}, [g.title]);
      if (yours && list.length) head.appendChild(el("span", { class: "badge ok", text: T.yours }));
      list.sort(function (a, b) { return a.name.localeCompare(b.name); });
      out.push(el("section", { class: "platform" + (yours ? " is-yours" : ""), "aria-label": g.title }, [
        head,
        el("ul", { class: "asset-list" }, list.map(function (a) { return assetItem(a, sums); }))
      ]));
    });

    if (!assets.length) {
      out.push(el("p", { text: T.noFiles }));
    }
    if (!sums && !assets.some(function (a) { return a && a.digest; })) {
      out.push(el("p", { class: "small muted", text: T.noSums }));
    }
    out.push(el("p", { class: "small" }, [T.older, link(RELEASES, T.olderLink), "."]));

    box.textContent = "";
    out.forEach(function (n) { box.appendChild(n); });
  }

  // ── Ablauf ───────────────────────────────────────────────────────────
  setStatus([el("p", { text: T.loading })]);

  fetch(apiUrl, { headers: { Accept: "application/vnd.github+json" } })
    .then(function (r) {
      if (r.status === 404) return { none: true };
      if (!r.ok) throw new Error("HTTP " + r.status);
      return r.json();
    })
    .then(function (rel) {
      if (rel && rel.none) {
        fallback(T.noneTitle, T.noneText);
        return;
      }
      // Echte API liefert eine Liste: neuestes veröffentlichtes Release (auch Vorabversion).
      // Ein einzelnes Objekt kommt nur vom Test-Override (?api=).
      if (Array.isArray(rel)) {
        rel = rel.filter(function (r) { return r && !r.draft; })[0];
        if (!rel) {
          fallback(T.noneTitle, T.noneText);
          return;
        }
      }
      if (!rel || typeof rel !== "object") throw new Error("unerwartete Antwort");
      var sumsAsset = (rel.assets || []).filter(function (a) { return a && /^sha256sums(\.txt)?$/i.test(a.name || ""); })[0];
      var sums = sumsAsset ? loadSums(sumsAsset) : Promise.resolve(null);
      return sums.then(function (s) { render(rel, s); });
    })
    .catch(function () {
      fallback(T.errorTitle, T.errorText);
    });
})();
