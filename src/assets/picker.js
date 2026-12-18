async (op,j)=>{
  const fail=error=>{throw {error}}
  const all=(selector,root=document)=>[...root.querySelectorAll(selector)].filter(e=>e.getClientRects().length&&getComputedStyle(e).visibility==='visible')
  const ladder=(...tiers)=>{for(const t of tiers){const a=t();if(a.length)return a}return []}
  const one=(a,error)=>a.length===1?a[0]:fail(error)
  const picker='flow-add-menu-popover-content'
  const enabled=e=>e.isConnected&&!e.disabled&&e.getAttribute('aria-disabled')!=='true'
  const label=e=>{
    const node=e.cloneNode(true)
    node.querySelectorAll('mat-icon,.google-symbols').forEach(i=>i.remove())
    return node.textContent.replace(/\s+/g,' ').trim()
  }
  const isWalkthrough=e=>e.matches('.walkthrough-dialog,flow-home-walkthrough-card,flow-home-walkthrough,flow-agent-centric-walkthrough,.walkthrough-overlay')||
    !!e.closest('flow-home-walkthrough-card,flow-home-walkthrough,flow-agent-centric-walkthrough,.walkthrough-overlay')
  const guard=()=>{
    if(location.origin!=='https://flow.google.com'||location.pathname!=='/project/'+j.project)fail('project changed')
    if([...document.querySelectorAll('iframe[src*="recaptcha/api2/bframe"]')].some(e=>{const r=e.getBoundingClientRect();if(r.width<=10||r.height<=10)return false;for(let p=e;p;p=p.parentElement){const s=getComputedStyle(p);if(s.visibility==='hidden'||s.display==='none'||s.opacity==='0')return false}return true}))fail('security challenge')
    if(all('flow-upload-consent-dialog,app-onboarding-dialog,.prompt-warning-button').length||
      all('[role=dialog]').some(e=>!e.matches(picker)&&!e.querySelector(picker)&&!isWalkthrough(e)))fail('owner confirmation required')
  }
  const dismissOverlays=()=>{
    const wt=ladder(
      ()=>all('flow-home-walkthrough-card,flow-agent-centric-walkthrough'),
      ()=>all('.walkthrough-dialog'),
      ()=>all('.walkthrough-overlay')
    )[0]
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
  const wait=async(test,error,ms=8000)=>{
    const deadline=performance.now()+ms
    let clears=0
    do{
      guard()
      if(dismissOverlays()){
        clears++
        if(clears>10)fail('walkthrough cannot be dismissed')
      }else{
        const v=test()
        if(v)return v
      }
      await new Promise(resolve=>setTimeout(resolve,40))
    }while(performance.now()<deadline)
    fail(error)
  }
  const click=e=>{guard();if(!enabled(e))fail('attachment control unavailable');e.click()}
  const thumb=img=>img?.getAttribute('src')?.match(/\/asb\/([A-Za-z0-9_-]+)/)?.[1]||''
  const snapshot=()=>[
    ...ladder(()=>all('flow-prompt-box button.chip-container:has(img)'),()=>all('button.chip-container:has(img)')).map(e=>({kind:'media',thumb:thumb(e.querySelector('img'))})),
    ...all('.mention-chip').map(e=>({kind:e.dataset.referenceType,name:e.textContent.trim().replace(/^@/,'').trim(),id:e.dataset.entityId||''}))
  ]
  const existing=(current=snapshot())=>{
    if(current.length!==j.previous.length||
      current.some((e,i)=>['name','id','thumb','kind'].some(k=>e[k]!==j.previous[i][k])))fail('bound assets changed')
  }
  const input=()=>one(all(picker+' input[type=text]'),'asset picker unavailable')
  const title=row=>row.querySelector('.asset-title')?.textContent.trim()||''
  const same=(a,b)=>a.toLowerCase()===b.toLowerCase()
  const resolve=()=>{
    if(j.target.character)return {query:j.target.character}
    const grid=ladder(()=>all('flow-image-tile img[data-media-id]'),()=>all('img[data-media-id]')).filter(e=>e.dataset.mediaId===j.target.media)
    if(!grid.length&&j.target.caption)return {query:j.target.caption}
    if(!grid.length)return false
    const img=one(grid,'ambiguous project image')
    const token=thumb(img)
    if(!token)return false
    const caption=(img.closest('flow-image-tile')||img.parentElement)?.querySelector('flow-tile-hover-footer .footer-title,.footer-title')?.textContent.trim()||j.target.caption||''
    return {query:caption.replace(/[.…]+$/u,'').replace(/\s+/gu,' ').trim().slice(0,200),token}
  }
  const selection=()=>{
    const field=input()
    if(field!==document.activeElement||field.value.trim()!==j.query)fail('picker input changed')
    const rows=all(picker+' button.asset-item[role=option]')
    const matches=rows.filter(row=>j.token?thumb(row.querySelector('img'))===j.token:same(title(row),j.query))
    if(matches.length>1)fail('ambiguous asset name or thumbnail')
    if(!matches.length||!enabled(matches[0])||(!j.target.character&&!thumb(matches[0].querySelector('img'))))return false
    const activeId=field.getAttribute('aria-activedescendant')
    const marked=rows.filter(r=>r.matches('.asset-item-active'))
    const active=activeId?document.getElementById(activeId)?.closest('button.asset-item'):marked.length===1?marked[0]:rows.length===1?rows[0]:null
    return {row:matches[0],active,delta:rows.indexOf(matches[0])-rows.indexOf(active)}
  }
  const key=(name,keyCode)=>{
    guard()
    const field=input()
    if(!enabled(field)||document.activeElement!==field)fail('picker lost focus')
    field.dispatchEvent(new KeyboardEvent('keydown',{key:name,code:name,keyCode,which:keyCode,bubbles:true,cancelable:true}))
  }
  try{
    guard()
    existing()
    if(op==='verify')return true
    if(op==='open'){
      if(all(picker).length)fail('picker already open')
      const target=await wait(resolve,'project image not in the visible grid')
      if(j.frame){
        const empty=ladder(()=>all('flow-prompt-box button.empty-chip'),()=>all('button.empty-chip'))
        if(empty.length!==2-j.previous.length)fail('unexpected frame slots')
        click(empty[0])
      }else if(!j.target.character){
        click(one(ladder(()=>all('flow-prompt-box button.add-menu-trigger'),()=>all('button.add-menu-trigger')),'add ingredients'))
      }else{
        const editor=one(all('[contenteditable=true]'),'composer unavailable')
        editor.focus()
        const range=document.createRange()
        range.selectNodeContents(editor)
        range.collapse(false)
        getSelection().removeAllRanges()
        getSelection().addRange(range)
        if(document.activeElement!==editor)fail('composer lost focus')
      }
      return {...j,...target}
    }
    if(op==='search'){
      await wait(()=>all(picker+' input[type=text]').length,'asset picker unavailable')
      const field=input()
      field.focus()
      field.select()
      if(!enabled(field)||document.activeElement!==field)fail('asset search unavailable')
      return j
    }
    if(op!=='commit')fail('unsupported attachment operation')
    const option=await wait(selection,'no matching asset in this project',18000)
    const expected=title(option.row)
    const selectedThumb=thumb(option.row.querySelector('img'))
    const before=j.previous.length
    if(j.frame){
      click(option.row)
      const confirm=()=>all(picker+' button.detail-add-to-prompt-btn')
      const settled=()=>!all(picker).length||snapshot().length>before
      const start=performance.now()
      await wait(()=>settled()||(performance.now()-start>1500&&confirm().length),'frame not bound')
      if(!settled())click(one(confirm(),'ambiguous frame confirmation'))
    }else{
      let current=option
      for(let n=0;current.active!==current.row&&n<32;n++){
        if(!current.active)fail('cannot identify active asset')
        key(current.delta>0?'ArrowDown':'ArrowUp',current.delta>0?40:38)
        const old=current.active
        current=await wait(()=>{const s=selection();return s.active&&s.active!==old&&s},'could not highlight asset',1000)
      }
      await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))
      const chosen=selection()
      if(!chosen||chosen.row!==chosen.active||title(chosen.row)!==expected||thumb(chosen.row.querySelector('img'))!==selectedThumb)fail('active asset changed')
      existing()
      key('Enter',13)
    }
    await wait(()=>{
      if(all(picker).length)return false
      const now=snapshot()
      return now.length===before+1&&(now[before].thumb===undefined||now[before].thumb)
    },'attachment not committed')
    const after=snapshot()
    existing(after.slice(0,before))
    const last=after[before]
    if(j.frame){
      if(j.token&&last.thumb&&j.token!==last.thumb)fail('wrong frame thumbnail')
    }else if(!j.target.character&&last.thumb!==undefined){
      if(!selectedThumb||last.thumb!==selectedThumb)fail('wrong reference thumbnail')
    }else{
      const kind=j.target.character?'entity':'media'
      if(!expected||last.kind!==kind||!same(last.name,expected))fail('wrong attachment type or title')
    }
    return after
  }catch(e){return {error:e.error||'asset picker unavailable'}}
}
