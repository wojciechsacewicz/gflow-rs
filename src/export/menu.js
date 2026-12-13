async (operation, job) => {
  const wait = ms => new Promise(resolve => setTimeout(resolve, ms))
  const fail = error => { throw {error} }
  const visible = el => el.getClientRects().length && getComputedStyle(el).visibility !== 'hidden'
  const all = (q, root=document) => [...root.querySelectorAll(q)].filter(visible)
  const one = (items, err) => items.length === 1 ? items[0] : fail(err)
  const disabled = el => el.disabled || el.getAttribute('aria-disabled') === 'true'
  const project = '/project/' + job.project
  const path = () => location.pathname.replace(/\/$/,'')
  const guard = () => {
    if(location.origin !== 'https://flow.google.com' ||
      (path() !== project && path() !== project+'/edit/'+job.media_id)) fail('export target changed')
    if(all('iframe[src*="recaptcha/api2/bframe"]').length) fail('security challenge')
    if(all('flow-upload-consent-dialog,.prompt-warning-button').length) fail('confirmation required')
  }
  const until = async (test, err) => {
    for(let i=0;i<200;i++){
      guard()
      const value = test()
      if(value) return value
      await wait(50)
    }
    fail(err)
  }
  const click = el => {
    guard()
    el.scrollIntoView({block:'center', inline:'nearest', behavior:'instant'})
    const r = el.getBoundingClientRect()
    if(!el.isConnected || disabled(el) || !visible(el) ||
       !el.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2))) fail('blocked export control')
    el.click()
  }
  const items = () => all('button[role=menuitem]')
  const buttons = () => all('button').filter(el =>
    all('mat-icon,.google-symbols', el).some(i=>i.textContent.trim()==='download'))
  const row = el => {
    const node=el.cloneNode(true)
    node.querySelectorAll('mat-icon,.google-symbols').forEach(e=>e.remove())
    const label=node.textContent.trim()
    const units=/(?<![\da-z])\d+[pk](?![\da-z])/ig
    const scales=[...label.matchAll(units)]
    if(!scales.length)return null
    if(scales.length!==1)fail('ambiguous resolution')
    const token=scales[0][0].toLowerCase()
    const resolution=token==='2160p'?'4K':token.endsWith('k')?token.toUpperCase():token
    const rest=label.replace(units,' ').trim()
    const digits=rest.match(/[0-9]+/g)||[]
    const invalid=/[+−.,-]\s*\d|\d\s*%/.test(rest)||/\p{Nd}/u.test(rest.replace(/[0-9]/g,''))
    const credits=!invalid&&digits.length===1?Number(digits[0]):null
    return {resolution, enabled:!disabled(el),credits,ambiguous:invalid||digits.length>1}
  }
  const read = () => items().map(el=>({el,offer:row(el)})).filter(r=>r.offer)
  try {
    guard()
    if(operation==='watch') {
      if(all('.cdk-overlay-pane [role=alertdialog]').length)fail('confirmation required')
      return true
    }
    if(operation==='open') {
      if(path()!==project || items().length || buttons().length)fail('unexpected initial export state')
      const selector=job.mode==='image'?'flow-image-tile img[data-media-id]':'flow-video-tile [data-media-id]'
      const tile=await until(()=>{
        const tiles=all(selector).filter(el=>el.dataset.mediaId===job.media_id)
        return tiles.length && one(tiles,'ambiguous media tile')
      },'media not visible in this project')
      click(tile)
      const download=await until(()=>{
        const list=buttons()
        return list.length && one(list,'ambiguous download menu')
      },'download button unavailable')
      if(items().length)fail('another menu is open')
      click(download)
      await until(()=>items().length, 'download menu unavailable')
      await wait(500)
      guard()
      const entries=read().map(r=>r.offer)
      if(!entries.length)fail('unreadable download menu')
      if(new Set(entries.map(o=>o.resolution)).size!==entries.length)fail('ambiguous download menu')
      if(job.mode==='image'&&entries.some(o=>o.resolution.endsWith('p')))fail('unexpected video menu')
      return {offers:entries,detail_path:path()}
    }
    if(operation!=='submit')fail('invalid export step')
    if(path()!==job.detail_path)fail('export target changed')
    const target=one(read().filter(r=>r.offer.resolution===job.resolution),'export option changed')
    if(!target.offer.enabled || target.offer.ambiguous || target.offer.credits!==job.credits)fail('credit_guard: export quote changed')
    click(target.el)
    return true
  } catch(e) { return {error:e.error||'unexpected export state'} }
}
