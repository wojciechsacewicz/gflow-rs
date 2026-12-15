async (op,j,parseCredits) => {
 const sleep = ms => new Promise(resolve => setTimeout(resolve,ms))
 const fail = error => {throw {error}}
 const visible = e => e.getClientRects().length && getComputedStyle(e).visibility !== 'hidden'
 const all = (s,p=document) => [...p.querySelectorAll(s)].filter(visible)
 const challenge = () => [...document.querySelectorAll('iframe[src*="recaptcha/api2/bframe"]')].some(e=>{
   const r=e.getBoundingClientRect()
   if(r.width<=10||r.height<=10)return false
   for(let p=e;p;p=p.parentElement){const s=getComputedStyle(p);if(s.visibility==='hidden'||s.display==='none'||s.opacity==='0')return false}
   return true
 })
 const one = (a,what) => a.length===1 ? a[0] : fail(what)
 const icon = (e,v) => all('mat-icon,.google-symbols',e).some(i=>i.textContent.trim()===v)
 const label = e => {
   const node=e.cloneNode(true)
   node.querySelectorAll('mat-icon,.google-symbols').forEach(i=>i.remove())
   return node.textContent.replace(/\s+/g,' ').trim()
 }
 const wait = async (test,what,tries=100) => {
   for(let i=0;i<tries;i++){
     if(location.origin!=='https://flow.google.com'||location.pathname!=='/project/'+j.project)fail('project changed')
     if(challenge())fail('security challenge')
     if(all('flow-upload-consent-dialog,[role=dialog],.prompt-warning-button').length)fail('confirmation required')
     const value=test()
     if(value)return value
     await sleep(40)
   }
   fail(what)
 }
 const box = e => {
   if(e.disabled||e.getAttribute('aria-disabled')==='true'||!visible(e))fail('control unavailable')
   e.scrollIntoView({block:'center',inline:'nearest',behavior:'instant'})
   const r=e.getBoundingClientRect()
   if(r.width<=0||r.height<=0)fail('control unavailable')
   const x=r.x+r.width/2,y=r.y+r.height/2
   const hit=document.elementFromPoint(x,y)
   if(hit&&!e.contains(hit)&&!hit.contains(e))fail('control unavailable')
   return {x,y,w:r.width,h:r.height}
 }
 const click = (e,done=false) => { throw {click:box(e),done} }
 const pane = () => one(all('.cdk-overlay-pane').filter(e=>all('[role=radiogroup]',e).length),'settings panel')
 const radios = () => all('[role=radio]',pane())
 const selected = e => e.getAttribute('aria-checked')==='true'
 const verify=[]
 const select = async (get,what) => {
   const target=get()
   if(!selected(target))click(target)
   await wait(()=>selected(get()),what)
   verify.push(()=>get().isConnected&&selected(get()))
 }
 const byIcon = v => select(()=>one(radios().filter(e=>icon(e,v)),v),v)
 const token = v => select(()=>one(radios().filter(e=>label(e).toLowerCase()===v.toLowerCase()),'setting '+v),'setting '+v)
 const uploadMenus=()=>all('button.mat-mdc-menu-trigger,button[aria-haspopup=menu]').filter(e=>!e.closest('flow-prompt-box')&&icon(e,'add'))
 const editor = () => one(all('[contenteditable=true]'),'composer')
 const chips = () => all('flow-prompt-box button.chip-container:has(img),.mention-chip')
 const picker = () => one(all('button:not(.aspect-ratio-menu-trigger)',pane()).filter(e=>icon(e,'arrow_drop_down')),'model picker')
 const video=j.mode==='video'
 const quote=()=>{
   const entries=all('flow-credit-cost-label.settings-credit-cost',pane())
   if(entries.length!==1)return null
   return parseCredits(label(entries[0]),j.count).credits
 }
 try{
   if(op==='projects'){
     const tab=all('flow-home-page button[role=tab]').find(e=>icon(e,'grid_view'))
     if(tab&&tab.getAttribute('aria-selected')!=='true'&&!all('a[href*="/project/"]').length)click(tab)
     for(let i=0;i<60&&!all('a[href*="/project/"]').length;i++)await sleep(40)
     return {projects:[...new Set(all('a[href*="/project/"]').map(a=>new URL(a.href).pathname.split('/')[2]).filter(id=>/^[\da-f-]{36}$/i.test(id)))]}
   }
   await wait(()=>true,'project')
   if(op==='closed'){
     await wait(()=>!all('.cdk-overlay-pane [role=menuitem]').length,'model menu still open')
     const closed=()=>!all('.cdk-overlay-pane [role=radiogroup],.cdk-overlay-backdrop').length
     if(!j._resumed&&all('.cdk-overlay-pane [role=radiogroup]').length)click(one(all('.settings-trigger-button'),'settings'))
     await wait(closed,'settings still open')
     return true
   }
   if(op==='grid'){
     const pending=all('flow-pending-tile').length
     const tiles=j.poll&&(pending||j.video)?[]:all('flow-image-tile img[data-media-id]')
       .filter(e=>!j.poll||!window.__gflowErrors?.prior?.has(e.dataset.mediaId))
       .map(e=>[e.dataset.mediaId,j.baseline?'':e.currentSrc||e.src])
     const errors=all('flow-error-tile,flow-failed-tile')
     const key=e=>e.dataset.mediaId||e.dataset.workflowId||e.querySelector('[data-media-id]')?.dataset.mediaId
     if(j.baseline)window.__gflowErrors={prior:new Set(tiles.map(t=>t[0])),nodes:new WeakSet(errors),ids:new Set(errors.map(key).filter(Boolean))}
     const baseline=window.__gflowErrors
     const fresh=errors.filter(e=>key(e)?!baseline?.ids.has(key(e)):!baseline?.nodes.has(e))
     const t=fresh.map(e=>e.innerText).join(' ')
     return {tiles,pending,failed:fresh.length,
       failure:{warning:/unusual activity|suspicious activity|captcha|verify your/i.test(t),
         daily:/daily (usage )?(limit|quota)|limit for today|try again tomorrow/i.test(t),
         limit:/limit|quota|capacity/i.test(t),policy:/policy|guidelines/i.test(t),
         signin:/sign in/i.test(t),access:/permission|access denied/i.test(t)}}
   }
   if(op==='focus'){
     const bar=all('.glue-cookie-notification-bar')[0]
     if(bar){
       const reject=all('button.glue-cookie-notification-bar__reject',bar)[0]
       if(reject)click(reject)
       else if(all('button',bar).length===1&&all('button.glue-cookie-notification-bar__accept',bar).length===1)click(all('button',bar)[0])
     }
     if(chips().length||editor().innerText.trim())fail('existing draft')
     const ed=editor()
     if(document.activeElement!==ed){
       const r=ed.getBoundingClientRect()
       if(!j._resumed&&r.width>0&&r.height>0)click(ed)
       ed.focus()
     }
     return true
   }
   if(op==='doctor'){
     const controls={composer:all('[contenteditable=true]').length===1,settings:all('.settings-trigger-button').length===1,
       upload:uploadMenus().length===1,ingredients:all('flow-prompt-box button.add-menu-trigger').length===1,
       submit:all('button').filter(e=>icon(e,'arrow_forward')).length===1}
     return {controls,ready:Object.values(controls).every(Boolean),submitted:false}
   }
   if(op==='uploaded'){
     return {ids:all('flow-image-tile img[data-media-id]').filter(img=>{
       const title=img.closest('flow-image-tile').querySelector('flow-tile-hover-footer .footer-title')?.textContent.trim()
       return title===j.name||title===j.name.split('.')[0]
     }).map(img=>img.dataset.mediaId)}
   }
   if(op==='upload'){
     const items=()=>all('.cdk-overlay-pane [role=menuitem]').filter(e=>icon(e,'upload'))
     if(!j._resumed)click(one(uploadMenus(),'upload toolbar'))
     await wait(()=>items().length,'upload item')
     click(one(items(),'upload item'),true)
   }
   if(op==='submit'||op==='confirm'){
     return await wait(()=>{
       const button=one(all('button').filter(e=>icon(e,'arrow_forward')),'submit button')
       if(button.disabled||button.getAttribute('aria-disabled')==='true')return false
       const copy=editor().cloneNode(true)
       copy.querySelectorAll('.mention-chip').forEach(e=>e.remove())
       const read=node=>{
         if(node.nodeType===Node.TEXT_NODE)return node.data
         if(node.nodeName==='BR')return '\n'
         const children=[...node.childNodes]
         if(children.length===1&&children[0].nodeName==='BR')return ''
         const block=n=>['P','DIV'].includes(n?.nodeName)
         return children.map((n,i)=>(i&&(block(n)||block(children[i-1]))?'\n':'')+read(n)).join('')
       }
       const plain=read(copy).replace(/[\u200b\ufeff]/g,'').replace(/\u00a0/g,' ').trim()
       if(plain!==j.prompt.replace(/\u00a0/g,' ').trim()||chips().length!==j.refs+j.frames)fail('prompt or references changed')
       const rect=button.getBoundingClientRect()
       const x=rect.x+rect.width/2,y=rect.y+rect.height/2
       return button.contains(document.elementFromPoint(x,y))?{x,y,w:rect.width,h:rect.height}:false
     },'submit button blocked',op==='confirm'?1:100)
   }
   const opened=()=>all('.cdk-overlay-pane [role=radiogroup]').length&&all('.cdk-overlay-pane [role=radio]').some(e=>icon(e,video?'videocam':'image'))
   if(!j._resumed){
     await wait(()=>!all('.cdk-overlay-pane [role=radiogroup]').length,'previous settings still open')
     await wait(()=>all('.settings-trigger-button').length,'settings unavailable')
     click(one(all('.settings-trigger-button'),'settings'))
   }
   await wait(opened,'settings panel')
   await byIcon(video?'videocam':'image')
   if(video)await byIcon(j.refs?'chrome_extension':'crop_free')
   const normalize=s=>s.replace(/^[^\p{L}\p{N}]+/u,'').trim()
   const match=e=>normalize(label(e))===normalize(j.model)
   const menuItems=()=>all('.cdk-overlay-pane [role=menuitem]')
   if(op==='models'){
     if(!menuItems().length)click(picker())
     await wait(()=>menuItems().length,'model menu')
     return {models:menuItems().map(label),mode:j.mode}
   }
   if(!match(picker())){
     if(!menuItems().length)click(picker())
     await wait(()=>menuItems().length,'model menu')
     click(one(menuItems().filter(match),'model missing or ambiguous'))
   }
   await wait(()=>!menuItems().length&&match(picker()),'model selection')
   if(op==='inspect')return {model:label(picker())}
   if(j.thinking){
     const group=one(all('[role=radiogroup]',pane()).filter(g=>{
       const a=all('[role=radio]',g)
       return [2,3].includes(a.length)&&!all('mat-icon,.google-symbols',g).length&&!a.some(e=>/\d/.test(label(e)))
     }),'thinking group')
     const options=all('[role=radio]',group)
     const levels=options.length===3?['low','medium','high']:['low','high']
     if(!levels.includes(j.thinking))fail('thinking unavailable')
     await select(()=>options[levels.indexOf(j.thinking)],'thinking')
   }
   const dropdown=()=>all('.aspect-ratio-menu-trigger',pane())[0]
   const ratio=e=>label(e).match(/\d+:\d+/)?.[0]===j.aspect
   if(dropdown()){
     if(!ratio(dropdown())){
       const aspectItems=()=>all('[role=menuitemradio]')
       if(!aspectItems().length)click(dropdown())
       await wait(()=>aspectItems().length,'aspect menu')
       click(one(aspectItems().filter(ratio),'aspect unavailable'))
     }
     await wait(()=>ratio(dropdown()),'aspect readback')
     verify.push(()=>ratio(dropdown()))
   }else{
     await byIcon({'1:1':'crop_square','16:9':'crop_16_9','9:16':'crop_9_16','4:3':'crop_landscape','3:4':'crop_portrait'}[j.aspect]||'missing_aspect')
   }
   if(video){
     const slider=one(all('flow-duration-slider input[type=range]',pane()),'duration slider')
     if(slider.min!=='0'||!['7','12'].includes(slider.max)||slider.step!=='1'||j.duration-3>Number(slider.max))fail('duration unavailable')
     if(Number(slider.value)!==j.duration-3)throw {slider:{box:box(slider),steps:j.duration-3}}
     const bound=()=>Number(slider.value)===j.duration-3&&all('.duration-slider-value',pane()).some(e=>Number(label(e).match(/^\d+/)?.[0])===j.duration)
     await wait(bound,'duration readback')
     verify.push(bound)
   }
   if(j.resolution)await token(j.resolution)
   await token('x'+j.count)
   await wait(()=>all('flow-credit-cost-label.settings-credit-cost',pane()).length,'missing credit quote')
   if(!match(picker()))fail('model changed')
   const credits=quote()
   await sleep((video?320:90)+Math.floor(Math.random()*(video?110:60)))
   if(credits===null||quote()!==credits)fail('credit_guard: unreadable or changed quote')
   if(!match(picker())||!verify.every(test=>test()))fail('selection changed')
   return {credits,settings_checked:true}
 }catch(e){
   if(e?.click)return e.done?{click:e.click,done:true}:{click:e.click}
   if(e?.slider)return {slider:e.slider}
   return {error:e.error||'unexpected composer state'}
 }
}
