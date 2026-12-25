/**
 * True while an IME composition is in progress. The Enter that confirms
 * a Chinese/Japanese/Korean composition candidate must NOT also submit
 * the form / pick the menu item underneath: with a CJK IME, pressing
 * Enter to commit the composed text is part of typing, not a command.
 * `keyCode === 229` covers browsers that report composition keydowns
 * with the legacy "process" key code instead of `isComposing`.
 */
export function isImeComposing(event: {
  isComposing?: boolean
  keyCode?: number
}): boolean {
  return event.isComposing === true || event.keyCode === 229
}
