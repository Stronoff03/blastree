// Settings: the optional token and the file limit, in chrome.storage.local.
// The saved token is never read back into the page.

import { DEFAULT_MAX_FILES, MAX_FILES_LIMIT } from "./pull.js";

const $ = (id) => document.getElementById(id);

async function refresh() {
  const { token, maxFiles } = await chrome.storage.local.get(["token", "maxFiles"]);
  $("token-state").textContent = token ? "A token is saved." : "No token saved.";
  $("max-files").value = String(maxFiles ?? DEFAULT_MAX_FILES);
}

function say(message) {
  $("saved").textContent = message;
}

$("save-token").addEventListener("click", async () => {
  const token = $("token").value.trim();
  if (!token) return say("Enter a token first.");
  if (!/^(github_pat_|ghp_)[A-Za-z0-9_]+$/.test(token)) {
    return say("That does not look like a GitHub personal access token.");
  }
  await chrome.storage.local.set({ token });
  $("token").value = "";
  say("Token saved.");
  await refresh();
});

$("remove-token").addEventListener("click", async () => {
  await chrome.storage.local.remove("token");
  say("Token removed.");
  await refresh();
});

$("save-limit").addEventListener("click", async () => {
  const value = Number($("max-files").value);
  if (!Number.isInteger(value) || value < 1 || value > MAX_FILES_LIMIT) {
    return say(`Enter a whole number from 1 to ${MAX_FILES_LIMIT}.`);
  }
  await chrome.storage.local.set({ maxFiles: value });
  say("Limit saved.");
});

refresh();
