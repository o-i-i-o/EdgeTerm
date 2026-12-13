// The palette in styles.css is the dark one until this attribute says
// otherwise, and the module bundle runs too late to set it: a deferred script
// may run after the first paint, so a light-theme user would see a dark page
// for a frame (issue #35). Reads the same key loadTheme() does in src/store.ts,
// and the list has to name every ThemeMode in src/types.ts; App.tsx keeps it in
// step afterwards. This is an external script so the strict CSP can stay
// `script-src 'self'` without a second hand-maintained inline hash.
try {
  var themes = ["dark", "light", "serialx-dark", "serialx-light"];
  var theme = localStorage.getItem("edgeterm.theme");
  if (themes.indexOf(theme) >= 0) {
    document.documentElement.dataset.theme = theme;
  }
} catch {
  // No storage: the default palette is the right one.
}
