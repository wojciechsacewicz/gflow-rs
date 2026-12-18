async (op,j) => {
  const fail=error=>{throw {error}}
  const visible=e=>e.getClientRects().length&&getComputedStyle(e).visibility!=='hidden'
  const all=(s,p=document)=>[...p.querySelectorAll(s)].filter(visible)
  const ladder=(...tiers)=>{for(const t of tiers){const a=t();if(a.length)return a}return []}
  const one=(a,error)=>a.length===1?a[0]:fail(error)
  const enabled=e=>!e.disabled&&e.getAttribute('aria-disabled')!=='true'
  const icons=e=>all('mat-icon,.google-symbols',e).map(i=>i.textContent.trim())
  const label=e=>{
    const node=e.cloneNode(true)
    node.querySelectorAll('mat-icon,.google-symbols').forEach(i=>i.remove())
    return node.textContent.replace(/\s+/g,' ').trim()
  }
  const normalize=s=>s.replace(/^[^\p{L}\p{N}]+/u,'').trim()
  const isWalkthrough=e=>e.matches('.walkthrough-dialog,flow-home-walkthrough-card,flow-home-walkthrough,flow-agent-centric-walkthrough,.walkthrough-overlay')||
    !!e.closest('flow-home-walkthrough-card,flow-home-walkthrough,flow-agent-centric-walkthrough,.walkthrough-overlay')
  const blockingDialogs=()=>[
    ...all('flow-upload-consent-dialog,app-onboarding-dialog,.prompt-warning-button'),
    ...all('[role=dialog]').filter(e=>!isWalkthrough(e))
  ]
  const walkthroughRoot=()=>ladder(
    ()=>all('flow-home-walkthrough-card,flow-agent-centric-walkthrough'),
    ()=>all('.walkthrough-dialog'),
    ()=>all('.walkthrough-overlay')
  )[0]
  const dismissOverlays=()=>{
    const wt=walkthroughRoot()
    if(wt){
      const btns=ladder(
        ()=>all('.walkthrough-actions button.walkthrough-action-button',wt),
        ()=>all('button.walkthrough-action-button',wt),
        ()=>all('button',wt)
      ).filter(enabled)
      const btn=btns.find(b=>/^(?:skip|dismiss|close|pomiń|zamknij)$/i.test(label(b)))||btns[btns.length-1]
      if(!btn)fail('walkthrough cannot be dismissed')
      btn.click()
      return true
    }
    const bar=all('.glue-cookie-notification-bar')[0]
    if(bar){
      const reject=all('button.glue-cookie-notification-bar__reject',bar).find(enabled)
      const accept=!all('button.glue-cookie-notification-bar__reject',bar).length&&all('button.glue-cookie-notification-bar__accept',bar).find(enabled)
      const btn=reject||accept
      if(btn){
        btn.click()
        return true
      }
    }
    return false
  }
  const diag=()=>({
    tags:[...new Set([...document.querySelectorAll('*')].filter(e=>e.tagName.startsWith('FLOW-')&&visible(e)).map(e=>e.tagName.toLowerCase()))].sort().slice(0,20),
    icons:[...new Set(all('mat-icon,.google-symbols').map(e=>e.textContent.trim()).filter(t=>/^[a-z0-9_]{1,32}$/.test(t)))].sort().slice(0,20),
    roles:[...new Set(all('[role]').map(e=>(e.getAttribute('role')||'').trim().toLowerCase()).filter(r=>/^[a-z-]{1,24}$/.test(r)))].sort().slice(0,16)
  })
  const route=j?.project?'/project/'+j.project:'/'
  const guard=()=>{
    if(location.origin!=='https://flow.google.com')fail('unexpected origin')
    if([...document.querySelectorAll('iframe[src*="recaptcha/api2/bframe"]')].some(e=>{const r=e.getBoundingClientRect();if(r.width<=10||r.height<=10)return false;for(let p=e;p;p=p.parentElement){const s=getComputedStyle(p);if(s.visibility==='hidden'||s.display==='none'||s.opacity==='0')return false}return true}))fail('security challenge')
    if(blockingDialogs().length)fail('confirmation required')
  }
  const loading=()=>all('flow-loading-page').some(e=>{
    const s=getComputedStyle(e)
    return s.pointerEvents!=='none'&&Number(s.opacity)>0
  })
  const wait=async(test,error)=>{
    let clears=0
    for(let i=0;i<200;i++){
      guard()
      if(location.pathname!==route){
        if(op!=='select_title'||location.pathname!=='/')fail('unexpected page')
      }else if(loading()){
      }else if(dismissOverlays()){
        clears++
        if(clears>10)fail('walkthrough cannot be dismissed')
      }else if(test())return
      await new Promise(resolve=>setTimeout(resolve,40))
    }
    fail(error)
  }
  const checkTarget=e=>{
    const r=e.getBoundingClientRect()
    if(!enabled(e)||!e.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2)))fail('control blocked')
  }
  try{
    if(op==='home'||op==='create'){
      const buttons=()=>ladder(
        ()=>all('flow-projects-grid button,flow-projects-page button').filter(e=>icons(e).includes('add')),
        ()=>all('button').filter(e=>!e.closest('header,nav,[role=banner],flow-prompt-box,flow-base-prompt-box,flow-creative-agent-prompt-box')&&icons(e).includes('add'))
      )
      const tabs=()=>ladder(
        ()=>all('flow-home-page button[role=tab]').filter(e=>icons(e).includes('grid_view')),
        ()=>all('[role=tab]').filter(e=>icons(e).includes('grid_view'))
      )
      await wait(()=>buttons().length||tabs().length,'project creation control missing')
      if(!buttons().length&&tabs().length){
        const tab=one(tabs(),'ambiguous projects tab')
        if(tab.getAttribute('aria-selected')!=='true'){
          checkTarget(tab)
          tab.click()
        }
        await wait(()=>buttons().length,'project creation control missing')
      }
      const button=one(buttons(),'ambiguous creation control')
      if(op==='create'){
        checkTarget(button)
        button.click()
      }
      return {ready:true}
    }
    if(op==='select_title'||op==='check_title'){
      const titles=()=>ladder(
        ()=>all('flow-editable-text input'),
        ()=>all('header input:not([type=search]):not([type=hidden]),[role=banner] input:not([type=search]):not([type=hidden])')
      )
      await wait(()=>titles().length,'project title unavailable')
      const field=one(titles(),'ambiguous project title')
      checkTarget(field)
      if(field.readOnly)fail('read-only project title')
      if(op==='select_title'){
        field.focus()
        field.select()
      }else if(field.value!==j.name)fail('title edit lost')
      if(document.activeElement!==field)fail('title focus lost')
      return {ready:true}
    }
    if(op!=='options')fail('invalid operation')
    const panes=()=>ladder(
      ()=>all('.cdk-overlay-pane').filter(p=>all('[role=radiogroup]',p).length),
      ()=>all('[role=menu],[role=listbox]').filter(p=>all('[role=radiogroup]',p).length)
    )
    const panel=()=>one(panes(),'ambiguous settings')
    const aspectTriggers=root=>ladder(
      ()=>all('.aspect-ratio-menu-trigger',root),
      ()=>all('button',root).filter(e=>icons(e).includes('arrow_drop_down')&&/\d+:\d+/.test(label(e)))
    )
    const creditLabels=root=>ladder(
      ()=>all('flow-credit-cost-label.settings-credit-cost',root),
      ()=>all('flow-credit-cost-label',root)
    )
    const sameModel=()=>{
      const p=panel()
      const aspects=new Set(aspectTriggers(p))
      const buttons=ladder(
        ()=>all('button[aria-label="Select model family"]',p),
        ()=>all('button:not(.aspect-ratio-menu-trigger)',p).filter(e=>!aspects.has(e)&&icons(e).includes('arrow_drop_down'))
      )
      return buttons.length===1&&normalize(label(buttons[0]))===normalize(j.model)
    }
    await wait(()=>sameModel()&&creditLabels(panel()).length,'model settings unavailable')
    const groups=all('[role=radiogroup]',panel()).map(g=>all('[role=radio]',g))
    const radios=groups.flat().filter(enabled)
    const tokens=radios.map(label)
    const unique=items=>[...new Set(items)]
    const resolution=unique(tokens.filter(s=>/^\d+(?:\.\d+)?[kp]$/i.test(s)))
    const count=unique(tokens.filter(s=>/^x\d+$/i.test(s)).map(s=>Number(s.slice(1))))
    const scales=ladder(
      ()=>all('flow-duration-slider input[type=range]',panel()).filter(enabled),
      ()=>all('input[type=range]',panel()).filter(enabled)
    )
    let duration=unique(tokens.filter(s=>/^\d+s$/i.test(s)).map(s=>Number(s.slice(0,-1))))
    if(scales.length===1&&scales[0].min==='0'&&['7','12'].includes(scales[0].max)&&scales[0].step==='1'){
      duration=Array.from({length:Number(scales[0].max)+1},(_,i)=>i+3)
    }
    const thinkingGroups=groups.filter(group=>[2,3].includes(group.length)&&group.every(e=>!icons(e).length&&!/\d/.test(label(e))))
    const thinking=[]
    if(j.mode==='image'&&thinkingGroups.length===1){
      const group=thinkingGroups[0]
      const levels=group.length===3?['low','medium','high']:['low','high']
      group.forEach((e,i)=>{if(enabled(e))thinking.push(levels[i])})
    }
    const ratios={crop_square:'1:1',crop_16_9:'16:9',crop_9_16:'9:16',crop_landscape:'4:3',crop_portrait:'3:4'}
    let aspects=unique(radios.flatMap(icons).map(icon=>ratios[icon]).filter(Boolean))
    const triggers=aspectTriggers(panel())
    const menu=()=>ladder(
      ()=>all('.cdk-overlay-pane [role=menuitemradio]'),
      ()=>all('[role=menuitemradio]')
    )
    if(triggers.length){
      if(menu().length)fail('another aspect menu already open')
      const toggle=one(triggers,'ambiguous aspect control')
      checkTarget(toggle)
      toggle.click()
      await wait(()=>menu().length,'aspect options unavailable')
      aspects=unique(menu().filter(enabled).map(e=>label(e).match(/(?<![\d:])\d+:\d+(?![\d:])/)?.[0]).filter(Boolean))
    }
    if(!sameModel()||!aspects.length||!count.length)fail('incomplete or changed settings')
    return {project:j.project,model:j.model,mode:j.mode,references:j.references,aspect_menu:!!triggers.length,
      aspects,count,resolution,thinking,duration,submitted:false,source:'composer'}
  }catch(e){return {error:e.error||'unrecognized Flow page',dom:diag()}}
}
