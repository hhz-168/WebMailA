/** Live rendering statistics shown in the vault card to make virtualization + lazy images observable. */
export const perfStats = $state({
  loadedImages: 0,
  renderedItems: 0,
  totalItems: 0,
  columns: 1,
  view: 'list' as 'list' | 'grid'
})

export function trackImageLoaded() {
  perfStats.loadedImages += 1
}

export function resetSessionImageCount() {
  perfStats.loadedImages = 0
}
