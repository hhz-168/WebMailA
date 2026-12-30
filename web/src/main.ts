import { mount } from 'svelte'
import '@fontsource-variable/manrope'
import '@fontsource-variable/fraunces'
import './app.css'
import App from './App.svelte'
import { initApiBase } from './lib/api'
import { initTheme } from './lib/theme.svelte'
import { initDensity } from './lib/density.svelte'
import { initReaderView } from './lib/readerView.svelte'
import { initDisplayMode } from './lib/displayMode.svelte'
import { initLocale } from './lib/i18n.svelte'

async function boot() {
  initLocale()
  initTheme()
  initDensity()
  initReaderView()
  initDisplayMode()
  try {
    await initApiBase()
  } catch (err) {
    console.error('[webmaila] 無法取得桌面後端位址，改用目前來源', err)
  }
  const target = document.getElementById('app')
  if (!target) throw new Error('找不到 #app 掛載點')
  mount(App, { target })
}

void boot()
