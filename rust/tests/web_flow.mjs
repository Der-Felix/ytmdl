import { randomBytes } from 'node:crypto'
import { readFileSync } from 'node:fs'
import assert from 'node:assert/strict'
import { engine, gateway, launch } from './browser.mjs'
import { watchViolations } from '../../scripts/browser/csp.mjs'
const origin = 'http://127.0.0.1:' + Number(process.argv[2])
const token = readFileSync(0,'utf8')
const password = randomBytes(24).toString('hex')
const browser = await launch()
try {
  const ctx=await browser.newContext({locale:'de-DE',serviceWorkers:'block'})
  const csp=await watchViolations(ctx,'Rust web')
  await ctx.addInitScript(()=>{
    window.__playCalls = 0
    HTMLMediaElement.prototype.play = function(){
      window.__playCalls++
      throw new Error('unexpected play')
    }
  })
  const page=await ctx.newPage()
  const errors=[]
  const failures=[]
  const external=[]
  await ctx.route('**/*',route=>{
    const url=new URL(route.request().url())
    if (url.origin===origin||['data:','blob:'].includes(url.protocol)) return route.continue()
    external.push(url.hostname)
    return route.abort()
  })
  page.on('pageerror',err=>errors.push(err.name))
  page.on('response',res=>{if(res.status()>=400) failures.push([new URL(res.url()).pathname,res.status()])})
  page.setDefaultTimeout(12000)
  await page.goto(origin+'/subscriptions')
  const input=(key,value)=>page.locator('input[name="'+key+'"]').fill(value)
  await input('token',token)
  await input('username','local-test')
  await input('password',password)
  await input('confirm',password)
  await page.locator('button[type=submit]').click()
  await page.locator('nav a[aria-current=page]').waitFor()
  // The navigation appears before the second subscription page is requested.
  // Verify the complete initial load before invalidating its session.
  const total = page.locator('#main [data-mode="all"] span')
  await total.waitFor()
  assert.equal(await total.innerText(), '1000')
  const logout = page.waitForResponse(r => r.request().method() === 'POST' &&
    new URL(r.url()).pathname === '/api/v1/auth/logout')
  await page.getByRole('button',{name:'Abmelden',exact:true}).click()
  assert.ok((await logout).ok())
  await page.waitForURL(origin+'/login')
  await input('username','local-test')
  await input('password',password)
  await page.locator('button[type=submit]').click()
  await page.locator('nav').waitFor()
  await page.locator('nav a[href="/subscriptions"]').click()
  if(process.env.WEB_TEST_SCOPE!=='shell'){
    const rows=page.locator('#main a[href^="/artists/"]')
    await rows.first().waitFor({state:"attached"})
    for(const width of [390,1000,1280,1440]){
      await page.setViewportSize({width,height:800})
      await page.waitForTimeout(100)
      if(width===390){
        const menu=page.locator('.rail-toggle')
        assert.ok(await page.locator('nav').isHidden())
        await menu.click()
        await page.locator('nav a[href="/settings/server"]').waitFor()
        assert.ok(await page.locator('nav').evaluate(n=>n.scrollWidth<=n.clientWidth))
        await page.keyboard.press('Escape')
        await page.locator('nav').waitFor({state:'hidden'})
        assert.ok(await menu.evaluate(b=>document.activeElement===b))
        const toggle=page.locator('.sub-options')
        const status=page.locator('.sub-filters select').first()
        assert.ok(await status.isHidden())
        assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
        await toggle.click()
        await status.waitFor({state:'visible'})
        await toggle.click()
        await status.waitFor({state:'hidden'})
      }
      assert.ok(await rows.first().evaluate(e=>e.getBoundingClientRect().width>=80),'artist link clipped at '+width)
    }
    await rows.first().waitFor()
    assert.ok(await rows.count()<100)
    await page.getByRole('button',{name:'Alle auswählen',exact:true}).click()
    await page.locator('[role=toolbar]').getByText('Pausieren',{exact:true}).click()
    await page.locator('#main button[title=Fortsetzen]').first().waitFor()
    await page.reload()
    await page.locator('#main button[title=Fortsetzen]').first().waitFor()
    if(process.env.WEB_TEST_SCOPE==='full') for(const url of ['/profile','/users','/library','/playlists','/favorites','/downloads','/settings/server','/search','/mixes','/listen','/player']){
      await page.locator('nav a[href="'+url+'"]').click()
      await page.waitForURL(origin+url)
      await page.waitForTimeout(300)
      const content=(await page.locator('#main').innerText()).trim()
      assert.ok(content.length>0 && !content.includes('Seite nicht gefunden'),url)
      if(url==='/users'){
        await page.locator('.account-table tbody tr').first().waitFor()
        assert.equal(await page.locator('.account-table tbody tr').count(),100)
        await page.getByRole('button',{name:'Nächste Seite',exact:true}).click()
        await page.getByText('Demo 101',{exact:true}).waitFor()
        assert.equal(await page.locator('.account-table tbody tr').count(),2)
        await page.getByRole('button',{name:'Vorherige Seite',exact:true}).click()
        await page.getByText('@local-test',{exact:true}).waitFor()
      }
      if(url==='/library'){
        // Exercise paging with more findings than a single dialog page.
        // Do not request a reorganization.
        const compatibility=origin+'/api/v1/library/compatibility'
        const issues=Array.from({length:201},(_,i)=>({id:String(i),kind:'rename',from:'before-'+i,to:'after-'+i}))
        await page.route(compatibility,r=>r.fulfill({json:{data:{files_scanned:201,issues}}}))
        await page.locator('#main').getByRole('button',{name:'Verwalten',exact:true}).click()
        await page.getByRole('button',{name:'Kompatibilität',exact:true}).click()
        const dialog=page.locator('dialog[open]')
        await dialog.getByLabel('before-0 auswählen',{exact:true}).check()
        const next=dialog.getByRole('button',{name:'Nächste Seite',exact:true})
        await next.click()
        await next.click()
        assert.equal(await dialog.locator('input[type=checkbox]').count(),1)
        await dialog.getByLabel('before-200 auswählen',{exact:true}).check()
        const previous=dialog.getByRole('button',{name:'Vorherige Seite',exact:true})
        await previous.click()
        await previous.click()
        assert.ok(await dialog.getByLabel('before-0 auswählen',{exact:true}).isChecked())
        await dialog.getByText('Reorganisieren (2)',{exact:true}).waitFor()
        await page.keyboard.press('Escape')
        await dialog.waitFor({state:'hidden'})
        await page.unroute(compatibility)
        await page.locator('#main .lib-tab').filter({hasText:'Titel'}).click()
        const tracks=page.locator('#main .lib-track-list button.lib-title')
        await tracks.first().waitFor()
        assert.ok(await tracks.count()<100,'track list must remain windowed')
        assert.ok((await tracks.first().innerText()).includes('Testtitel'))
        const heart=page.locator('#main .lib-track-list button[aria-label*="Favoriten"]').first()
        await heart.waitFor()
        const saved=page.waitForResponse(r=>r.request().method()==='PUT' && r.url().includes('/favorites/'))
        await heart.click()
        assert.ok((await saved).ok())
      }
      if(url==='/favorites') await page.getByText(/^Testtitel /).first().waitFor()
      if(url==='/playlists'){
        await page.getByRole('button',{name:'Neue Playlist',exact:true}).click()
        await page.locator('form input[required]').fill('Lokale Testliste')
        await page.getByRole('button',{name:'Erstellen',exact:true}).click()
        await page.getByText('Lokale Testliste',{exact:true}).first().waitFor()
        await page.reload()
        await page.getByText('Lokale Testliste',{exact:true}).first().waitFor()
      }
      assert.equal(await page.evaluate(()=>window.__playCalls),0)
      assert.equal(await page.locator('audio').evaluateAll(nodes=>nodes.some(n=>!n.paused)),false)
    }
  }
  assert.deepEqual(external,[])
  assert.deepEqual(errors,[])
  assert.deepEqual(failures,[])
  if(process.env.WEB_TEST_SCOPE==='full'){
    const offlineCtx=await browser.newContext()
    const offline=await offlineCtx.newPage()
    offline.setDefaultTimeout(12000)
    const local=await gateway(Number(process.argv[2]))
    await offline.goto(local.origin+'/offline')
    await offline.locator('.offline h1').waitFor()
    await offline.waitForFunction(()=>navigator.serviceWorker.controller!==null)
    assert.ok(await offline.evaluate(async ()=>{
      const keys=await caches.keys()
      const urls=(await Promise.all(keys.map(async key=>(await caches.open(key)).keys()))).flat().map(r=>new URL(r.url).pathname)
      return urls.some(path=>path.endsWith('.wasm'))&&!urls.some(path=>path.startsWith('/api/'))
    }))
    local.close()
    await offline.reload()
    await offline.locator('.offline h1').waitFor()
    await offlineCtx.close()
  }
  csp.assertNone()
  console.log('Standalone WASM setup, logout, login, navigation and CSP passed:',engine,process.env.WEB_TEST_SCOPE)
} finally { await browser.close() }
