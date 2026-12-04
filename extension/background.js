// Opens the side panel when the toolbar button is clicked. Nothing else runs
// in the background: no requests, timers or listeners on pages (SPEC §10.8).
chrome.sidePanel.setPanelBehavior({ openPanelOnActionClick: true }).catch((error) => {
  console.error("Blastree: cannot set the side panel behavior", error);
});
