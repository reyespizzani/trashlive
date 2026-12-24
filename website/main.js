"use strict";

// The page works without any of this: the buttons already link to the latest release.

const LATEST = "https://api.github.com/repos/reyespizzani/trashlive/releases/latest";

/** Which file of the release goes on each button. The .msi is left out on purpose. */
const INSTALLERS = { windows: ".exe", macos: ".dmg" };

/** Phones and tablets get no highlight: there is nothing for them to install.
 *  iPads identify themselves as Macs, but only they have a touch screen. */
function detectOS() {
  const agent = navigator.userAgent;
  if (/Windows NT/.test(agent)) return "windows";
  if (/Macintosh/.test(agent) && navigator.maxTouchPoints < 2) return "macos";
  return null;
}

async function linkLatestRelease() {
  const response = await fetch(LATEST, { headers: { Accept: "application/vnd.github+json" } });
  if (!response.ok) return;
  const release = await response.json();
  document.getElementById("version").textContent = release.tag_name;
  for (const [id, extension] of Object.entries(INSTALLERS)) {
    const asset = release.assets.find(({ name }) => name.endsWith(extension));
    if (asset) document.getElementById(id).href = asset.browser_download_url;
  }
}

const os = detectOS();
if (os) document.documentElement.dataset.os = os;

linkLatestRelease().catch(() => {
  // Offline, blocked or malformed answer: the default links stay in place.
});
