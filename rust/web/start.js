import init from './ytmdl.js'
try {
  await init()
  if ('serviceWorker' in navigator) {
    navigator.serviceWorker.register('/offline-sw.js').catch(() => {})
  }
} catch {
  const hint = document.createElement('p')
  hint.textContent = 'YTMDL konnte nicht geladen werden. Bitte aktualisiere die Seite.'
  hint.setAttribute('role', 'alert')
  document.body.append(hint)
}
