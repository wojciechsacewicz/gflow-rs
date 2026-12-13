new Promise(resolve => {
  const snapshot = () => ({
    origin: location.origin, path: location.pathname,
    navigation_error: location.protocol === "chrome-error:",
    ready: !!document.querySelector('.settings-trigger-button,flow-projects-page'),
    challenge: !!document.querySelector('iframe[src*="recaptcha/api2/bframe"]')
  })
  const finish = state => {
    observer.disconnect()
    clearTimeout(timer)
    resolve(state)
  }
  const check = () => {
    const s = snapshot()
    if(s.navigation_error || s.ready || s.challenge || s.origin === 'https://accounts.google.com' || s.path === '/about')finish(s)
  }
  const observer = new MutationObserver(check)
  const timer = setTimeout(()=>finish(snapshot()),1000)
  observer.observe(document,{subtree:true,childList:true,attributes:true,attributeFilter:['class','src']})
  check()
})
