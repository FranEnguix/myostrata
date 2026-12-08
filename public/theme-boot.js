// Applies the user's explicit theme choice before the first paint. The value is
// a non-sensitive mirror of the persisted setting ("light" | "dark" | "system").
(function applyStoredTheme() {
  try {
    var stored = window.localStorage.getItem("myostrata.theme");
    if (stored === "light" || stored === "dark") {
      document.documentElement.dataset.theme = stored;
    }
  } catch (_error) {
    // Storage may be unavailable; the system theme applies.
  }
})();
