(text,count=1) => {
  const raw=text.trim().replace(/\s+/g,' ')
  if (/^(?:free|bezpłatnie|za darmo)$/iu.test(raw)) return {credits:0,ambiguous:false}
  const match=/^(?:\((\d+)\)|(?:generating will use |uses |costs |zużywa |kosztuje |(?:cost|credits|koszt|kredyty): ?)?(\d+)(?: (?:AI )?(?:credits?|kredyt(?:y|ów|u)?)(?:( per video| za film| na film)| per generation| za generację)?)?)$/iu.exec(raw)
  const n=match?Number(match[1]??match[2])*(match[3]?count:1):null
  const credits=Number.isSafeInteger(n)?n:null
  return {credits,ambiguous:credits===null && raw.length>0}
}
