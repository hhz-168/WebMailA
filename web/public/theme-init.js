// Pre-paint theme resolution (mirrors lib/theme.svelte.ts): stamp
// data-theme before the stylesheet/app loads so a reload never
// flashes the wrong theme. External file so the CSP can keep
// script-src 'self' without inline-script hashes.
;(function () {
  var mode = 'system'
  try {
    mode = localStorage.getItem('webmaila.theme') || 'system'
  } catch (e) {}
  var dark =
    mode === 'dark' ||
    (mode !== 'light' &&
      window.matchMedia &&
      window.matchMedia('(prefers-color-scheme: dark)').matches)
  var root = document.documentElement
  root.dataset.theme = dark ? 'dark' : 'light'
  var density = 'normal'
  try {
    density = localStorage.getItem('webmaila.density') === 'compact' ? 'compact' : 'normal'
  } catch (e) {}
  root.dataset.density = density
  root.style.colorScheme = dark ? 'dark' : 'light'
  root.style.background = dark ? '#0c1611' : '#ede7db'
})()
