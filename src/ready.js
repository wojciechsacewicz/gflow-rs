new Promise(resolve => {
  const snapshot = () => ({
    origin: location.origin, path: location.pathname,
    navigation_error: location.protocol === "chrome-error:",
    missing: [...document.querySelectorAll('h1,h2,[role=alert]')].some(e=>e.getClientRects().length && /^(project not found|project has been deleted|this project no longer exists)[.!]?$/i.test(e.innerText.trim())),
    ready: !([...document.querySelectorAll('flow-loading-page')].some(e=>{const r=e.getBoundingClientRect(),s=getComputedStyle(e);return r.width>0&&r.height>0&&s.visibility!=='hidden'&&s.display!=='none'&&s.pointerEvents!=='none'&&Number(s.opacity)>0})) && (!!document.querySelector('.settings-trigger-button,flow-projects-page,flow-projects-grid,flow-home-page button[role=tab],flow-home-walkthrough,flow-home-walkthrough-card,flow-agent-centric-walkthrough,flow-agent-mode-switch,flow-prompt-box,flow-creative-agent-prompt-box,button[role=tab],[contenteditable=true]') || (location.pathname === '/' && !!document.querySelector('a[href*="/project/"]'))),
    challenge: [...document.querySelectorAll('iframe[src*="recaptcha/api2/bframe"]')].some(e=>{const r=e.getBoundingClientRect();if(r.width<=10||r.height<=10)return false;for(let p=e;p;p=p.parentElement){const s=getComputedStyle(p);if(s.visibility==='hidden'||s.display==='none'||s.opacity==='0')return false}return true})
  })
  const finish = state => {
    observer.disconnect()
    clearTimeout(timer)
    resolve(state)
  }
  const check = () => {
    const s = snapshot()
    if(s.navigation_error || s.missing || s.ready || s.challenge || s.origin === 'https://accounts.google.com' || s.path === '/about')finish(s)
  }
  const observer = new MutationObserver(check)
  const timer = setTimeout(()=>finish(snapshot()),1000)
  observer.observe(document,{subtree:true,childList:true,attributes:true,attributeFilter:['class','src']})
  check()
})
