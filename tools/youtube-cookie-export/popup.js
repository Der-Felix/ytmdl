// Exports the youtube.com cookies of the window this popup was opened in as a
// Netscape cookies.txt, the format yt-dlp and a YTMDL media session read.
// The file is built in memory and handed to the browser's own download; the
// extension makes no network request and stores nothing.

const button = document.getElementById("export");
const status = document.getElementById("status");
const accountInput = document.getElementById("account");
const robotsButton = document.getElementById("open-robots");
const steps = document.getElementById("steps");

const ROBOTS_URL = "https://www.youtube.com/robots.txt";
const STEP_ORDER = ["incognito", "signin", "robots", "export", "finish"];

function say(text, kind) {
  status.textContent = text;
  status.dataset.kind = kind || "";
}

async function activeTab() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  return tab;
}

// The cookie store of the window the popup belongs to. A private window has
// its own store; without this the export would silently read the normal one.
async function storeOfThisWindow(tab) {
  const stores = await chrome.cookies.getAllCookieStores();
  const match = tab ? stores.find((s) => s.tabIds.includes(tab.id)) : undefined;
  return match ? match.id : undefined;
}

async function youtubeCookies(tab) {
  const storeId = await storeOfThisWindow(tab);
  return chrome.cookies.getAll({ domain: "youtube.com", ...(storeId ? { storeId } : {}) });
}

// Without a login cookie the export is an anonymous session and would meet
// the same bot check on the server.
function isSignedIn(cookies) {
  return cookies.some((c) => c.name === "SID" || c.name === "__Secure-3PSID");
}

function isRobotsTab(tab) {
  // tab.url is only visible for youtube.com, the one host the extension may read.
  return !!(tab && typeof tab.url === "string" && /^https:\/\/www\.youtube\.com\/robots\.txt/.test(tab.url));
}

// The guide checks itself off: every step the extension can observe is marked
// done, and the first one that is not becomes the current step.
function showProgress(done) {
  let currentSet = false;
  for (const name of STEP_ORDER) {
    const item = steps.querySelector(`[data-step="${name}"]`);
    if (!item) continue;
    if (done[name]) {
      item.dataset.state = "done";
      item.removeAttribute("aria-current");
    } else if (!currentSet) {
      item.dataset.state = "current";
      item.setAttribute("aria-current", "step");
      currentSet = true;
    } else {
      item.dataset.state = "todo";
      item.removeAttribute("aria-current");
    }
  }
}

let exported = false;

async function refresh() {
  try {
    const tab = await activeTab();
    const cookies = await youtubeCookies(tab);
    showProgress({
      incognito: !!(tab && tab.incognito),
      signin: isSignedIn(cookies),
      robots: isRobotsTab(tab),
      export: exported,
      finish: false,
    });
  } catch {
    showProgress({});
  }
}

// C0 and C1 control characters (line breaks included) and the Unicode line
// and paragraph separators.
const CONTROL_CHARS = new RegExp("[\\x00-\\x1f\\x7f-\\x9f" + String.fromCharCode(0x2028, 0x2029) + "]+", "g");

// The account label typed into the popup, as one line: line breaks and other
// control characters become spaces, so the label cannot start a new line in
// the file. Nothing is read from the page or the browser profile.
function accountLabel() {
  const raw = accountInput ? accountInput.value : "";
  const line = raw.replace(CONTROL_CHARS, " ").trim();
  return Array.from(line).slice(0, 254).join("").trim();
}

// One line per cookie:
// domain, include subdomains, path, secure, expiry (unix seconds), name, value.
// An account label goes into a "#" comment right after the header; yt-dlp
// skips comment lines and YTMDL reads the label from it.
function toNetscape(cookies, account) {
  const lines = ["# Netscape HTTP Cookie File"];
  if (account) lines.push("# YTMDL-Account: " + account);
  lines.push("");
  for (const c of cookies) {
    const domain = c.hostOnly ? c.domain : c.domain.startsWith(".") ? c.domain : "." + c.domain;
    lines.push(
      [
        (c.httpOnly ? "#HttpOnly_" : "") + domain,
        c.hostOnly ? "FALSE" : "TRUE",
        c.path,
        c.secure ? "TRUE" : "FALSE",
        c.session || !c.expirationDate ? "0" : String(Math.floor(c.expirationDate)),
        c.name,
        c.value,
      ].join("\t"),
    );
  }
  return lines.join("\n") + "\n";
}

function save(text) {
  const url = URL.createObjectURL(new Blob([text], { type: "text/plain" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = "cookies.txt";
  document.body.appendChild(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

// Loads robots.txt in the tab the popup belongs to. The popup closes with the
// navigation; opening it again shows the step checked off.
robotsButton.addEventListener("click", async () => {
  try {
    const tab = await activeTab();
    if (tab) await chrome.tabs.update(tab.id, { url: ROBOTS_URL });
    window.close();
  } catch (err) {
    say("Tab ließ sich nicht öffnen: " + (err && err.message ? err.message : String(err)), "error");
  }
});

button.addEventListener("click", async () => {
  button.disabled = true;
  say("");
  try {
    const cookies = await youtubeCookies(await activeTab());
    if (cookies.length === 0) {
      say("Keine Cookies von youtube.com in diesem Fenster. Erst dort anmelden.", "error");
      return;
    }
    const signedIn = isSignedIn(cookies);
    save(toNetscape(cookies, accountLabel()));
    exported = signedIn;
    say(
      signedIn
        ? `${cookies.length} Cookies gespeichert.`
        : `${cookies.length} Cookies gespeichert, aber ohne Anmeldung. Erst bei YouTube anmelden.`,
      signedIn ? "ok" : "error",
    );
    await refresh();
  } catch (err) {
    say("Export fehlgeschlagen: " + (err && err.message ? err.message : String(err)), "error");
  } finally {
    button.disabled = false;
  }
});

refresh();
