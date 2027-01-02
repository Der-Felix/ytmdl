// Browser and local network for the web flows. WEB_BROWSER selects the engine.
import { createRequire } from 'node:module'
import net from 'node:net'
const playwright = createRequire(new URL('../../scripts/browser/package.json', import.meta.url))('playwright')
export const engine = process.env.WEB_BROWSER || 'chromium'

// Muted, and everything but the local server goes to a closed port.
const options = {
  proxy: { server: 'http://127.0.0.1:1', bypass: '127.0.0.1' },
  args: engine === 'chromium' ? ['--mute-audio'] : [],
  firefoxUserPrefs: { 'media.volume_scale': '0.0' },
}
export const launch = () => playwright[engine].launch(options)
// A normal profile. WebKit stores no Blobs in IndexedDB in a private one.
export const profile = (folder, context) => playwright[engine].launchPersistentContext(folder, { ...options, ...context })

// A second way to the server that can really go down. Playwright's setOffline
// also fails pages that a service worker answers in WebKit.
export async function gateway(port) {
  const sockets = new Set()
  const server = net.createServer(client => {
    const upstream = net.connect(port, '127.0.0.1')
    for (const [socket, other] of [[client, upstream], [upstream, client]]) {
      sockets.add(socket)
      socket.on('error', () => {})
      socket.on('close', () => { sockets.delete(socket); other.destroy() })
      socket.pipe(other)
    }
  })
  await new Promise(done => server.listen(0, '127.0.0.1', done))
  return {
    origin: 'http://127.0.0.1:' + server.address().port,
    close() {
      server.close()
      for (const socket of sockets) socket.destroy()
    },
  }
}
