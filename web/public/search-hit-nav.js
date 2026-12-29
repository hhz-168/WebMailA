// Search-hit navigation inside the sandboxed original-HTML iframe.
// Served as a same-origin file because srcdoc documents inherit the
// app CSP (script-src 'self'), which blocks inline scripts even
// with a nonce. The mail HTML itself is sanitized before this is
// injected; this script only accepts an index from the parent
// window and marks/scrolls the corresponding search hit.
window.addEventListener('message', function (e) {
  if (e.source !== window.parent) return
  var d = e.data
  if (!d || d.type !== 'webmaila-search-hit') return
  var marks = document.querySelectorAll('mark.search-hit')
  marks.forEach(function (m) {
    m.classList.remove('current')
  })
  var i = d.index
  if (typeof i !== 'number' || i < 0 || i >= marks.length) return
  marks[i].classList.add('current')
  if (d.scroll) marks[i].scrollIntoView({ block: 'center', behavior: 'smooth' })
  window.parent.postMessage({ type: 'webmaila-search-hit-applied', index: i }, '*')
})
window.parent.postMessage({ type: 'webmaila-search-hit-ready' }, '*')
