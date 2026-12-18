async (step, job, parseCredits) => {
  const box = 'flow-edit-video-prompt-box'
  const pane = '.cdk-overlay-pane flow-prompt-box-settings'
  const trigger = box + ' button.settings-trigger-button'
  const slider = pane + ' flow-duration-slider input[type=range]'
  const editor = box + ' .ProseMirror'
  const fail = error => { throw {error} }
  const visible = el => el.getClientRects().length && getComputedStyle(el).visibility !== 'hidden'
  const all = selector => [...document.querySelectorAll(selector)].filter(visible)
  const ladder = (...tiers) => { for (const t of tiers) { const a = t(); if (a.length) return a } return [] }
  const one = (items, name) => items.length === 1 ? items[0] : fail(name)
  const icon = (el, name) => [...el.querySelectorAll('mat-icon,.google-symbols')].some(i=>i.textContent.trim()===name)
  const diag = () => ({
    tags:[...new Set([...document.querySelectorAll('*')].filter(e=>e.tagName.startsWith('FLOW-')&&visible(e)).map(e=>e.tagName.toLowerCase()))].sort().slice(0,20),
    icons:[...new Set(all('mat-icon,.google-symbols').map(e=>e.textContent.trim()).filter(t=>/^[a-z0-9_]{1,32}$/.test(t)))].sort().slice(0,20),
    roles:[...new Set(all('[role]').map(e=>(e.getAttribute('role')||'').trim().toLowerCase()).filter(r=>/^[a-z-]{1,24}$/.test(r)))].sort().slice(0,16)
  })
  const disabled = el => el.disabled || el.getAttribute('aria-disabled') === 'true'
  const sleep = ms => new Promise(resolve=>setTimeout(resolve, ms))
  const label = e => {
    const node=e.cloneNode(true)
    node.querySelectorAll('mat-icon,.google-symbols').forEach(i=>i.remove())
    return node.textContent.replace(/\s+/g,' ').trim()
  }
  const isWalkthrough = e => e.matches('.walkthrough-dialog,flow-home-walkthrough-card,flow-home-walkthrough,flow-agent-centric-walkthrough,.walkthrough-overlay') ||
    !!e.closest('flow-home-walkthrough-card,flow-home-walkthrough,flow-agent-centric-walkthrough,.walkthrough-overlay')
  const dismissOverlays = () => {
    const wt = ladder(
      ()=>all('flow-home-walkthrough-card,flow-agent-centric-walkthrough'),
      ()=>all('.walkthrough-dialog'),
      ()=>all('.walkthrough-overlay')
    )[0]
    if(wt){
      const btns=ladder(
        ()=>[...wt.querySelectorAll('.walkthrough-actions button.walkthrough-action-button')].filter(visible),
        ()=>[...wt.querySelectorAll('button.walkthrough-action-button')].filter(visible),
        ()=>[...wt.querySelectorAll('button')].filter(visible)
      ).filter(b=>!disabled(b))
      const btn=btns.find(b=>/^(?:skip|dismiss|close|pomiń|zamknij)$/i.test(label(b)))||btns[btns.length-1]
      if(!btn)fail('walkthrough cannot be dismissed')
      btn.click()
      return true
    }
    const bar = all('.glue-cookie-notification-bar')[0]
    if(bar){
      const reject=[...bar.querySelectorAll('button.glue-cookie-notification-bar__reject')].filter(visible).find(b=>!disabled(b))
      const accept=![...bar.querySelectorAll('button.glue-cookie-notification-bar__reject')].filter(visible).length &&
        [...bar.querySelectorAll('button.glue-cookie-notification-bar__accept')].filter(visible).find(b=>!disabled(b))
      const btn=reject||accept
      if(btn){
        btn.click()
        return true
      }
    }
    return false
  }
  const verify = () => {
    if (location.origin !== 'https://flow.google.com' ||
        location.pathname.replace(/\/$/,'') !== '/project/'+job.project+'/edit/'+job.media_id) fail('wrong clip editor')
    if ([...document.querySelectorAll('iframe[src*="recaptcha/api2/bframe"]')].some(e=>{const r=e.getBoundingClientRect();if(r.width<=10||r.height<=10)return false;for(let p=e;p;p=p.parentElement){const s=getComputedStyle(p);if(s.visibility==='hidden'||s.display==='none'||s.opacity==='0')return false}return true})) fail('security challenge')
    if (all('flow-upload-consent-dialog,app-onboarding-dialog,.prompt-warning-button').length ||
        all('[role=dialog]').some(e=>!isWalkthrough(e))) fail('owner review required')
  }
  const wait = async (test, reason) => {
    let clears = 0
    for(let i=0;i<200;i++){
      verify()
      if(dismissOverlays()){
        clears++
        if(clears>10)fail('walkthrough cannot be dismissed')
      }else{
        const result = test()
        if(result) return result
      }
      await sleep(50)
    }
    fail(reason)
  }
  const control = async (selector,filter=()=>true) => wait(()=>{
    const items = all(selector).filter(filter)
    return items.length && one(items, 'ambiguous clip control')
  },'clip control unavailable')
  const position = el => {
    const rect=el.getBoundingClientRect()
    const x=rect.x+rect.width/2,y=rect.y+rect.height/2
    if(disabled(el) || !el.contains(document.elementFromPoint(x,y))) fail('blocked clip control')
    return {x,y,w:rect.width,h:rect.height}
  }
  const click = el => {
    verify()
    position(el)
    el.click()
  }
  const isOmni = el => {
    const label=el.cloneNode(true)
    label.querySelectorAll('mat-icon,.google-symbols').forEach(icon=>icon.remove())
    return /\bOmni\s+(?:1\.2\s+Flash|Flash\s+1\.2)\b/i.test(label.textContent)
  }
  const model = () => one(all(box+' button').filter(el=>icon(el,'arrow_drop_down')),'clip model selector')
  const edit = job.action === 'edit'
  const editors = () => ladder(()=>all(editor), ()=>all(box+' [contenteditable=true]'), ()=>all('[contenteditable=true]'))
  const sliders = () => ladder(()=>all(slider), ()=>all(pane+' input[type=range]'), ()=>all('.cdk-overlay-pane input[type=range]'))
  const prompt = () => one(editors(), 'clip control missing or ambiguous').innerText.replace(/[\u200b\ufeff]/g,'').trim()
  const checkPrompt = () => {
    if(prompt()!==job.prompt.trim() || all(box+' .mention-chip').length) fail('clip prompt changed')
    if(edit && !isOmni(model())) fail('clip model changed')
  }
  const quote = () => {
    const labels=all(edit ? box+' flow-credit-cost-label' : pane+' flow-credit-cost-label')
    if(labels.length!==1)return null
    const node=labels[0].cloneNode(true)
    node.querySelectorAll('mat-icon,.google-symbols').forEach(e=>e.remove())
    return parseCredits(node.textContent).credits
  }
  const durationMatches = () => {
    const input=one(sliders(), 'clip control missing or ambiguous')
    const shown=(input.closest('flow-duration-slider')||input.parentElement)?.innerText.match(/\d+/g)
    return Number(input.value)===job.duration && shown?.some(v=>Number(v)===job.duration)
  }
  try {
    verify()
    if(step==='focus') {
      if(edit) {
        const button=await control(box+' button',el=>icon(el,'arrow_drop_down'))
        if (!isOmni(button)) {
          click(button)
          click(await control('.cdk-overlay-pane [role=menuitem]',isOmni))
          await wait(()=>!all('.cdk-overlay-pane [role=menuitem]').length && isOmni(model()),'edit model unavailable')
        }
      } else {
        click(await control('flow-scene-timeline button.add-clip-button'))
        click(await control('.cdk-overlay-pane [role=menuitem]',el=>icon(el,'keyboard_double_arrow_right')))
      }
      const input=await wait(()=>{const a=editors();return a.length&&one(a,'ambiguous clip control')},'clip control unavailable')
      if(!input.isContentEditable || prompt() || all(box+' .mention-chip').length)fail('clip editor contains a draft or is unavailable')
      input.focus()
      if(document.activeElement!==input) fail('cannot focus clip editor')
      return true
    }
    checkPrompt()
    if(step==='price') {
      if(!edit){
        click(await control(trigger))
        const input=await wait(()=>{const a=sliders();return a.length&&one(a,'ambiguous clip control')},'clip control unavailable')
        if(disabled(input) || input.step!=='1' || !/^\d+$/.test(input.min) || !/^\d+$/.test(input.max) ||
           +input.min>job.duration || +input.max<job.duration)fail('extend duration unavailable')
        if(Number(input.value)!==job.duration){
          input.value=String(job.duration)
          for(const kind of ['input','change'])input.dispatchEvent(new Event(kind,{bubbles:true}))
        }
        await wait(durationMatches,'extend duration unconfirmed')
      }
      const price=await wait(()=>quote()===null ? null : {credits:quote()},'credit_guard: unreadable quote')
      const deadline=performance.now()+3000
      do {
        await sleep(150)
        verify()
        checkPrompt()
        if((!edit&&!durationMatches()) || quote()!==price.credits)fail('credit_guard: clip quote changed')
      } while(performance.now()<deadline)
      return price
    }
    if(step==='target'){
      await wait(()=>!all(pane+',.cdk-overlay-backdrop').length,'clip settings still open')
      const button=await wait(()=>{
        const a=ladder(()=>all(box+' flow-generate-icon-button button'),()=>all(box+' button').filter(el=>icon(el,'arrow_forward')))
        return a.length&&one(a,'ambiguous clip control')
      },'clip control unavailable')
      checkPrompt()
      if(edit&&quote()!==job.credits)fail('credit_guard: clip quote changed')
      return position(button)
    }
    fail('unknown clip operation')
  }catch(e){return {error:e.error||'unexpected clip editor state',dom:diag()}}
}
