// Pre-paint theme resolution (mirrors lib/theme.svelte.ts): stamp
// data-theme/data-scheme before the stylesheet/app loads so a reload
// never flashes the wrong theme. External file so the CSP can keep
// script-src 'self' without inline-script hashes. Keep the map in sync
// with THEME_CATALOG (scheme + background per theme id); stored values
// from before multi-theme ('light' | 'dark' | 'system') still resolve.
;(function () {
  var THEMES = {
    light: ['light', '#ede7db'],
    outlook: ['light', '#dbe6f2'],
    sakura: ['light', '#f6e3e8'],
    seasalt: ['light', '#d9ece8'],
    dark: ['dark', '#0c1611'],
    midnight: ['dark', '#070f1c'],
    graphite: ['dark', '#101010'],
    lavender: ['dark', '#130f22']
  }
  var mode = 'system'
  try {
    mode = localStorage.getItem('webmaila.theme') || 'system'
  } catch (e) {}
  if (mode !== 'system' && !THEMES[mode]) mode = 'system'
  var resolved =
    mode === 'system'
      ? window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches
        ? 'dark'
        : 'light'
      : mode
  var root = document.documentElement
  root.dataset.theme = resolved
  root.dataset.scheme = THEMES[resolved][0]
  var density = 'normal'
  try {
    density = localStorage.getItem('webmaila.density') === 'compact' ? 'compact' : 'normal'
  } catch (e) {}
  root.dataset.density = density
  root.style.colorScheme = THEMES[resolved][0]
  root.style.background = THEMES[resolved][1]
})()
