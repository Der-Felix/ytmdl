// Kept here because the application empties the body when it starts.
const boot = document.getElementById('boot')
function fail(title, text) {
  const heading = boot.querySelector('h1')
  heading.textContent = title
  boot.querySelector('.scripted').textContent = text
  boot.classList.add('failed')
  // WebKit answers a module that was missing once from its cache, even after a reload.
  boot.querySelector('.primary').onclick = async (event) => {
    event.preventDefault()
    await fetch(new URL('./ytmdl.js', import.meta.url), { cache: 'reload' }).catch(() => {})
    location.reload()
  }
  document.body.textContent = ''
  document.body.append(boot)
  heading.focus()
}
const unsupported = () =>
  fail(
    'Dieser Browser kann YTMDL nicht ausführen',
    'YTMDL braucht einen aktuellen Browser mit WebAssembly. Aktualisiere ihn oder öffne YTMDL in einem anderen Browser. Ein strenger Schutzmodus kann WebAssembly ebenfalls sperren.',
  )
// After a trap the application's state is unusable, so nothing on the page would react any more.
const crashed = () =>
  fail('YTMDL wurde unerwartet beendet', 'In der Oberfläche ist ein Fehler aufgetreten. Deine Musik auf dem Server ist davon nicht betroffen. Lade die Seite neu.')

if (typeof WebAssembly !== 'object') unsupported()
else {
  const trapped = (error) => error instanceof WebAssembly.RuntimeError
  addEventListener('error', (event) => trapped(event.error) && crashed())
  addEventListener('unhandledrejection', (event) => trapped(event.reason) && crashed())
  try {
    const { default: init } = await import('./ytmdl.js')
    await init()
    if ('serviceWorker' in navigator) {
      navigator.serviceWorker.register('/offline-sw.js').catch(() => {})
    }
  } catch (error) {
    if (trapped(error)) crashed()
    else if (error instanceof WebAssembly.CompileError || error instanceof WebAssembly.LinkError) unsupported()
    else if (!navigator.onLine) {
      fail('Du bist offline', 'YTMDL konnte ohne Verbindung nicht geladen werden. Sobald du wieder online bist, lädt die Seite von selbst neu.')
      addEventListener('online', () => location.reload())
    } else
      fail('YTMDL konnte nicht geladen werden', 'Die Programmdateien sind gerade nicht erreichbar. Vielleicht startet der Server neu. Lade die Seite gleich noch einmal.')
  }
}
