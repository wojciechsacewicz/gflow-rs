async (op,j,parseCredits) => {
 const sleep = ms => new Promise(resolve => setTimeout(resolve,ms))
 let blockDiag = null
 const tagName = e => e?.tagName ? e.tagName.toLowerCase() : 'none'
 const safeCls = e => [...(e?.classList||[])].filter(c=>/^(?:glue|walkthrough|settings|flow|cdk|mat|mdc|agent|prompt|banner|dialog|overlay|cookie)[a-z0-9_-]{0,30}$/i.test(c)).slice(0,2)
 const fail = (error,extra) => { if(extra)blockDiag=extra; throw {error} }
 const visible = e => e.getClientRects().length && getComputedStyle(e).visibility !== 'hidden'
 const all = (s,p=document) => [...p.querySelectorAll(s)].filter(visible)
 const ladder = (...tiers) => { for (const t of tiers) { const a = t(); if (a.length) return a } return [] }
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
 const isWalkthrough = e => e.matches('.walkthrough-dialog,flow-home-walkthrough-card,flow-home-walkthrough,flow-agent-centric-walkthrough,.walkthrough-overlay') ||
   !!e.closest('flow-home-walkthrough-card,flow-home-walkthrough,flow-agent-centric-walkthrough,.walkthrough-overlay')
 const blockingDialogs = () => [
   ...all('flow-upload-consent-dialog,app-onboarding-dialog,.prompt-warning-button'),
   ...all('[role=dialog]').filter(e=>!isWalkthrough(e))
 ]
 const walkthroughRoot = () => ladder(
   ()=>all('flow-home-walkthrough-card,flow-agent-centric-walkthrough'),
   ()=>all('.walkthrough-dialog'),
   ()=>all('.walkthrough-overlay')
 )[0]
 const walkthroughDismiss = root => {
   const btns=ladder(
     ()=>all('.walkthrough-actions button.walkthrough-action-button',root),
     ()=>all('button.walkthrough-action-button',root),
     ()=>all('button',root)
   )
   return btns.find(b=>/^(?:skip|dismiss|close|pomiń|zamknij)$/i.test(label(b)))||btns[btns.length-1]||null
 }
 const cookieBar = () => all('.glue-cookie-notification-bar')[0]
 const cookieDismiss = bar => {
   const reject=all('button.glue-cookie-notification-bar__reject',bar)[0]
   if(reject)return reject
   const accept=all('button.glue-cookie-notification-bar__accept',bar)[0]
   return accept&&!all('button.glue-cookie-notification-bar__reject',bar).length?accept:null
 }
 const diag = () => ({
   tags:[...new Set([...document.querySelectorAll('*')].filter(e=>e.tagName.startsWith('FLOW-')&&visible(e)).map(e=>e.tagName.toLowerCase()))].sort().slice(0,20),
   icons:[...new Set(all('mat-icon,.google-symbols').map(e=>e.textContent.trim()).filter(t=>/^[a-z0-9_]{1,32}$/.test(t)))].sort().slice(0,20),
   roles:[...new Set(all('[role]').map(e=>(e.getAttribute('role')||'').trim().toLowerCase()).filter(r=>/^[a-z-]{1,24}$/.test(r)))].sort().slice(0,16),
   ...(blockDiag?{block:blockDiag}:{})
 })
 const guard = (isProject=true) => {
   if(location.origin!=='https://flow.google.com')fail('project changed')
   if(isProject&&location.pathname!=='/project/'+j?.project)fail('project changed')
   if(challenge())fail('security challenge')
   if(blockingDialogs().length)fail('confirmation required')
 }
 const wait = async (test,what,tries=100,isProject=true) => {
   for(let i=0;i<tries;i++){
     guard(isProject)
     const value=test()
     if(value)return value
     await sleep(40)
   }
   fail(what)
 }
 const box = e => {
   if(e.disabled||e.getAttribute('aria-disabled')==='true'||!visible(e))fail('control unavailable',['disabled',tagName(e),...safeCls(e)])
   e.scrollIntoView({block:'center',inline:'nearest',behavior:'instant'})
   const r=e.getBoundingClientRect()
   if(r.width<=0||r.height<=0)fail('control unavailable',['empty_rect',tagName(e)])
   const x=r.x+r.width/2,y=r.y+r.height/2
   const hit=document.elementFromPoint(x,y)
   if(hit&&!e.contains(hit)&&!hit.contains(e)){
     let flowHost=hit
     while(flowHost&&!flowHost.tagName.startsWith('FLOW-'))flowHost=flowHost.parentElement
     fail('control unavailable',['occluded',tagName(e),...safeCls(e),tagName(hit),...safeCls(hit),tagName(flowHost)])
   }
   return {x,y,w:r.width,h:r.height}
 }
 const reachable = (e,allowDisabled=false) => {
   if(!e||!visible(e)){blockDiag=['hidden',tagName(e)];return false}
   if(!allowDisabled&&(e.disabled||e.getAttribute('aria-disabled')==='true')){blockDiag=['disabled',tagName(e),...safeCls(e)];return false}
   e.scrollIntoView({block:'center',inline:'nearest',behavior:'instant'})
   const r=e.getBoundingClientRect()
   if(r.width<=0||r.height<=0){blockDiag=['empty_rect',tagName(e)];return false}
   const hit=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2)
   if(hit&&!e.contains(hit)&&!hit.contains(e)){
     let flowHost=hit
     while(flowHost&&!flowHost.tagName.startsWith('FLOW-'))flowHost=flowHost.parentElement
     blockDiag=['occluded',tagName(e),...safeCls(e),tagName(hit),...safeCls(hit),tagName(flowHost)]
     return false
   }
   return true
 }
 const click = (e,done=false) => { throw {click:box(e),done} }
 const prepClick = (e,prep) => { throw {click:box(e),prep} }
 const panes = () => ladder(
   ()=>all('.cdk-overlay-pane').filter(e=>all('[role=radiogroup]',e).length),
   ()=>all('[role=menu],[role=listbox]').filter(e=>all('[role=radiogroup]',e).length)
 )
 const pane = () => one(panes(),'settings panel')
 const radios = () => all('[role=radio]',pane())
 const selected = e => e.getAttribute('aria-checked')==='true'
 const verify=[]
 const select = async (get,what) => {
   const target=get()
   if(!selected(target)){
     for(let i=0;i<30;i++){
       guard(true)
       const el=get()
       const r=el.getBoundingClientRect()
       const hit=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2)
       if(!hit||el.contains(hit)||hit.contains(el))break
       await sleep(40)
     }
     click(get())
   }
   await wait(()=>selected(get()),what)
   verify.push(()=>get().isConnected&&selected(get()))
 }
 const byIcon = v => select(()=>one(radios().filter(e=>icon(e,v)),v),v)
 const token = v => select(()=>one(radios().filter(e=>label(e).toLowerCase()===v.toLowerCase()),'setting '+v),'setting '+v)
 const settingsButtons=()=>ladder(
   ()=>all('flow-prompt-box button.settings-trigger-button'),
   ()=>all('.settings-trigger-button'),
   ()=>all('button[aria-label="Settings trigger"]'),
   ()=>all('button').filter(e=>icon(e,'tune')||icon(e,'sliders'))
 )
 const agentToggles=()=>ladder(
   ()=>all('flow-agent-mode-switch button,flow-agent-mode-toggle-chip button'),
   ()=>all('flow-prompt-box button[aria-pressed],flow-creative-agent-prompt-box button[aria-pressed],flow-base-prompt-box button[aria-pressed]')
     .filter(e=>/flow agent|^agent$/i.test(e.getAttribute('aria-label')||label(e))||icon(e,'spark')||icon(e,'spark_off'))
 )
 const agentActive=e=>e.getAttribute('aria-pressed')==='true'||e.classList.contains('checked')||e.classList.contains('agent-mode-chip-checked')||icon(e,'spark')
 const inAgentMode=()=>agentToggles().some(agentActive)||all('flow-creative-agent-prompt-box').length>0
 const uploadMenus=()=>all('button.mat-mdc-menu-trigger,button[aria-haspopup=menu]').filter(e=>!e.closest('flow-prompt-box,flow-base-prompt-box,flow-creative-agent-prompt-box')&&icon(e,'add'))
 const ingredientsButtons=()=>ladder(
   ()=>all('flow-prompt-box button.add-menu-trigger'),
   ()=>all('button.add-menu-trigger')
 )
 const submitButtons=()=>ladder(
   ()=>all('flow-prompt-box flow-generate-icon-button button'),
   ()=>all('flow-generate-icon-button button'),
   ()=>all('button').filter(e=>icon(e,'arrow_forward'))
 )
 const editors=()=>ladder(
   ()=>all('flow-prompt-box [contenteditable=true]'),
   ()=>all('[contenteditable=true]')
 )
 const editor = () => one(editors(),'composer')
 const chips = () => ladder(
   ()=>all('flow-prompt-box button.chip-container:has(img),.mention-chip'),
   ()=>all('button.chip-container:has(img),.mention-chip')
 )
 const imageTiles = () => ladder(
   ()=>all('flow-image-tile img[data-media-id]'),
   ()=>all('img[data-media-id]')
 )
 const aspectTriggers = root => ladder(
   ()=>all('.aspect-ratio-menu-trigger',root),
   ()=>all('button',root).filter(e=>icon(e,'arrow_drop_down')&&/\d+:\d+/.test(label(e)))
 )
 const creditLabels = root => ladder(
   ()=>all('flow-credit-cost-label.settings-credit-cost',root),
   ()=>all('flow-credit-cost-label',root)
 )
 const picker = () => {
   const p=pane()
   const aspects=new Set(aspectTriggers(p))
   return one(ladder(
     ()=>all('button[aria-label="Select model family"]',p),
     ()=>all('button:not(.aspect-ratio-menu-trigger)',p).filter(e=>!aspects.has(e)&&icon(e,'arrow_drop_down'))
   ),'model picker')
 }
 const loading = () => all('flow-loading-page').some(e => {
   const s = getComputedStyle(e)
   return s.pointerEvents !== 'none' && Number(s.opacity) > 0
 })
 const settlePrep = async (isProject=true) => {
   const until = async (test,tries=30) => {
     for(let i=0;i<tries;i++){
       guard(isProject)
       if(test())return
       await sleep(40)
     }
   }
   if(loading())await wait(()=>!loading(),'page still loading',150,isProject)
   if(j?._prep_kind==='walkthrough')await until(()=>!walkthroughRoot())
   if(j?._prep_kind==='cookie')await until(()=>!cookieBar())
   if(j?._prep_kind==='agent')await until(()=>!inAgentMode()&&settingsButtons().length>0)
   if(j?._prep_kind==='settings_open')await until(()=>panes().length>0,40)
 }
 const stableBox = async (e,isProject=true) => {
   for(let i=0;i<25;i++){
     const a=box(e)
     await sleep(40)
     guard(isProject)
     const b=box(e)
     if(Math.abs(a.x-b.x)<1&&Math.abs(a.y-b.y)<1&&Math.abs(a.w-b.w)<1&&Math.abs(a.h-b.h)<1)return b
   }
   return box(e)
 }
 const dismissOverlays = async (isProject=true) => {
   await settlePrep(isProject)
   const wt=walkthroughRoot()
   if(wt){
     const btn=walkthroughDismiss(wt)
     if(!btn)fail('walkthrough cannot be dismissed')
     prepClick(btn,'walkthrough')
   }
   const bar=cookieBar()
   if(bar){
     const btn=cookieDismiss(bar)
     if(btn)prepClick(btn,'cookie')
   }
 }
 const ensureNormalMode = async () => {
   if(inAgentMode()){
     const active=agentToggles().filter(agentActive)
     const toggle=active.length===1?active[0]:agentToggles().length===1?agentToggles()[0]:null
     if(!toggle)fail('agent mode active')
     prepClick(toggle,'agent')
   }
 }
 const video=j?.mode==='video'
 const quote=()=>{
   const entries=creditLabels(pane())
   if(entries.length!==1)return null
   return parseCredits(label(entries[0]),j.count).credits
 }
 try{
   if(op==='projects'){
     guard(false)
     await dismissOverlays(false)
     const tab=ladder(
       ()=>all('flow-home-page button[role=tab]').filter(e=>icon(e,'grid_view')),
       ()=>all('[role=tab]').filter(e=>icon(e,'grid_view'))
     )[0]
     if(tab&&tab.getAttribute('aria-selected')!=='true'&&!all('a[href*="/project/"]').length)click(tab)
     for(let i=0;i<60&&!all('a[href*="/project/"]').length;i++){
       guard(false)
       await sleep(40)
     }
     return {projects:[...new Set(all('a[href*="/project/"]').map(a=>new URL(a.href).pathname.split('/')[2]).filter(id=>/^[\da-f-]{36}$/i.test(id)))]}
   }
   await wait(()=>true,'project')
   if(op==='closed'){
     await dismissOverlays(true)
     await wait(()=>!all('.cdk-overlay-pane [role=menuitem]').length,'model menu still open')
     const closed=()=>!panes().length&&!all('.cdk-overlay-backdrop').length&&!all('.cdk-overlay-pane [role=menuitemradio]').length
     if(j?._resumed){
       for(let i=0;i<30&&!closed();i++){guard(true);await sleep(40)}
     }
     if(closed())return true
     const backdrops=all('.cdk-overlay-backdrop')
     if(backdrops.length){
       const bd=backdrops[backdrops.length-1]
       const r=bd.getBoundingClientRect()
       const pts=[[r.x+16,r.y+16],[r.right-16,r.y+16],[r.x+16,r.bottom-16],[r.right-16,r.bottom-16],[r.x+r.width/2,r.y+16]]
       const pt=pts.find(([x,y])=>x>=0&&y>=0&&x<innerWidth&&y<innerHeight&&document.elementFromPoint(x,y)===bd)
       if(pt)throw {click:{x:pt[0],y:pt[1],w:16,h:16}}
     }
     if(panes().length)click(one(settingsButtons(),'settings'))
     await wait(closed,'settings still open')
     return true
   }
   if(op==='grid'){
     const pending=all('flow-pending-tile,[data-pending-tile]').length
     const tiles=j.poll&&(pending||j.video)?[]:imageTiles()
       .filter(e=>!j.poll||!window.__gflowErrors?.prior?.has(e.dataset.mediaId))
       .map(e=>[e.dataset.mediaId,j.baseline?'':e.currentSrc||e.src])
     const errors=all('flow-error-tile,flow-failed-tile,[data-error-tile]')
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
     await dismissOverlays(true)
     await ensureNormalMode()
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
     await dismissOverlays(true)
     await ensureNormalMode()
     const check=(list,allowDisabled=false)=>list.length===1&&reachable(list[0],allowDisabled)
     const controls={composer:check(editors(),true),settings:check(settingsButtons()),
       upload:check(uploadMenus()),ingredients:check(ingredientsButtons()),
       submit:check(submitButtons(),true)}
     const ready=Object.values(controls).every(Boolean)
     return ready?{controls,ready,submitted:false}:{controls,ready,submitted:false,dom:diag()}
   }
   if(op==='uploaded'){
     return {ids:imageTiles().filter(img=>{
       const title=(img.closest('flow-image-tile')||img.parentElement)?.querySelector('flow-tile-hover-footer .footer-title,.footer-title')?.textContent.trim()
       return title===j.name||title===j.name.split('.')[0]
     }).map(img=>img.dataset.mediaId)}
   }
   if(op==='upload'){
     await dismissOverlays(true)
     const items=()=>all('.cdk-overlay-pane [role=menuitem],[role=menuitem]').filter(e=>icon(e,'upload'))
     if(!j?._resumed)throw {click:await stableBox(one(uploadMenus(),'upload toolbar'))}
     await wait(()=>items().length,'upload item')
     throw {click:await stableBox(one(items(),'upload item')),done:true}
   }
   if(op==='submit'||op==='confirm'){
     if(op==='submit'){
       await dismissOverlays(true)
       await ensureNormalMode()
     }else{
       if(inAgentMode())fail('agent mode active')
       if(walkthroughRoot()||cookieBar())fail('control unavailable')
     }
     return await wait(()=>{
       const button=one(submitButtons(),'submit button')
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
   await dismissOverlays(true)
   await ensureNormalMode()
   const opened=()=>panes().length&&all('[role=radio]',pane()).some(e=>icon(e,video?'videocam':'image'))
   if(!panes().length){
     await wait(()=>settingsButtons().length,'settings unavailable')
     const target=await stableBox(one(settingsButtons(),'settings'))
     throw {click:target,prep:'settings_open'}
   }
   await wait(opened,'settings panel')
   await byIcon(video?'videocam':'image')
   if(video)await byIcon(j.refs?'chrome_extension':'crop_free')
   const normalize=s=>s.replace(/^[^\p{L}\p{N}]+/u,'').trim()
   const match=e=>normalize(label(e))===normalize(j.model)
   const menuItems=()=>ladder(()=>all('.cdk-overlay-pane [role=menuitem]'),()=>all('[role=menuitem]'))
   if(op==='models'){
     if(!menuItems().length)click(picker())
     await wait(()=>menuItems().length,'model menu')
     return {models:menuItems().map(label),mode:j.mode}
   }
   if(!match(picker())){
     if(!menuItems().length)click(picker())
     await wait(()=>menuItems().length,'model menu')
     throw {click:await stableBox(one(menuItems().filter(match),'model missing or ambiguous'))}
   }
   await wait(()=>!menuItems().length&&all('.cdk-overlay-backdrop').length<=1&&match(picker()),'model selection')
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
   const dropdown=()=>aspectTriggers(pane())[0]
   const ratio=e=>label(e).match(/\d+:\d+/)?.[0]===j.aspect
   if(dropdown()){
     if(!ratio(dropdown())){
       const aspectItems=()=>all('[role=menuitemradio]')
       if(!aspectItems().length)click(dropdown())
       await wait(()=>aspectItems().length,'aspect menu')
       throw {click:await stableBox(one(aspectItems().filter(ratio),'aspect unavailable'))}
     }
     await wait(()=>!all('[role=menuitemradio]').length&&all('.cdk-overlay-backdrop').length<=1&&ratio(dropdown()),'aspect readback')
     verify.push(()=>ratio(dropdown()))
   }else{
     await byIcon({'1:1':'crop_square','16:9':'crop_16_9','9:16':'crop_9_16','4:3':'crop_landscape','3:4':'crop_portrait'}[j.aspect]||'missing_aspect')
   }
   if(video){
     const slider=one(ladder(()=>all('flow-duration-slider input[type=range]',pane()),()=>all('input[type=range]',pane())),'duration slider')
     if(slider.min!=='0'||!['7','12'].includes(slider.max)||slider.step!=='1'||j.duration-3>Number(slider.max))fail('duration unavailable')
     if(Number(slider.value)!==j.duration-3)throw {slider:{box:box(slider),steps:j.duration-3}}
     const bound=()=>{
       if(Number(slider.value)!==j.duration-3)return false
       const values=ladder(()=>all('.duration-slider-value',pane()),()=>[slider.closest('flow-duration-slider')||slider.parentElement].filter(Boolean))
       return values.some(e=>(label(e).match(/\d+/g)||[]).some(n=>Number(n)===j.duration))
     }
     await wait(bound,'duration readback')
     verify.push(bound)
   }
   if(j.resolution)await token(j.resolution)
   await token('x'+j.count)
   await wait(()=>creditLabels(pane()).length,'missing credit quote')
   if(!match(picker()))fail('model changed')
   const credits=quote()
   await sleep((video?320:90)+Math.floor(Math.random()*(video?110:60)))
   if(credits===null||quote()!==credits)fail('credit_guard: unreadable or changed quote')
   if(!match(picker())||!verify.every(test=>test()))fail('selection changed')
   return {credits,settings_checked:true}
 }catch(e){
   if(e?.click){
     const out={click:e.click}
     if(e.done)out.done=true
     if(e.prep)out.prep=e.prep
     return out
   }
   if(e?.slider)return {slider:e.slider}
   return {error:e.error||'unexpected composer state',dom:diag()}
 }
}
