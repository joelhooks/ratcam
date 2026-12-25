import { eye, robot, sliders, type Word } from "./timing.js";

export function timingPage(words: readonly Word[]) {
  const data = JSON.stringify({ robot, eye, sliders, words }).replaceAll("<", "\\u003c");
  return `<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Ratcam · Timing</title>
<style>
* { box-sizing:border-box }
body { margin:0 auto; padding:22px; max-width:1160px; background:#faf9f5; color:#222124; font:16px/1.4 system-ui,sans-serif; --ink:#c40061; accent-color:var(--ink) }
header, nav, label, footer { display:flex; align-items:center; gap:10px; flex-wrap:wrap }
h1 { font-size:26px; letter-spacing:-1px; margin:0 auto 0 0 }
button { font:inherit; cursor:pointer; color:inherit; background:none; border:1px solid #96928f; padding:6px 14px; border-radius:5px }
button:hover { border-color:var(--ink) }
button[aria-pressed=true] { background:#28272b; border-color:#28272b; color:white }
#play { background:var(--ink); color:white; border-color:var(--ink) }
button:focus-visible, input:focus-visible { outline:3px solid #2254be; outline-offset:3px }
main { display:grid; grid-template-columns:1.9fr 1fr; gap:26px; align-items:center; margin:20px 0 }
img { display:block; width:100%; aspect-ratio:16/9; background:#26272b; object-fit:contain; color:white }
label { margin:10px 0; gap:2px; font-weight:550 }
output,small,#time { font:14px ui-monospace,monospace; color:#625c58 }
output { margin-left:auto; color:var(--ink) }
input { margin:0; width:100%; height:24px; cursor:pointer }
p { font-size:14px; color:#615b58; margin:6px 0 0 }
input.offset { appearance:none; background:linear-gradient(#474348,#474348) center/2px 14px no-repeat, linear-gradient(to right,#ddd9d6 var(--a),var(--ink) var(--a),var(--ink) var(--b),#ddd9d6 var(--b)) center/100% 6px no-repeat }
input.offset::-webkit-slider-thumb { appearance:none; width:16px; height:16px; border-radius:50%; background:var(--ink) }
input.offset::-moz-range-thumb { background:var(--ink); border:none; border-radius:50% }
.ends { display:flex; justify-content:space-between; width:100%; color:#68615e; font-size:13px; font-weight:400 }
#words { display:flex; flex-wrap:wrap; gap:6px 9px; margin-top:14px; font-size:15px }
#words span { text-align:center; color:#736d69; border-bottom:3px solid transparent }
#words small { display:block; margin:2px 0 5px }
#words .chosen { color:var(--ink); font-weight:700 }
#words .skipped { text-decoration:line-through }
#words .now { border-color:#222124 }
#words small { font-size:12px }
svg { width:100%; display:block; overflow:visible; min-width:610px }
section { overflow:auto; padding:12px 0 }
footer { border-top:1px solid #cdc9c5; padding-top:12px }
#note { margin-right:auto }
@media(max-width:800px) { main { grid-template-columns:1fr; gap:14px } body { padding:12px } label { margin:7px 0 } }
</style>
<header><h1>Ratcam / Timing</h1><button id="copy">Copy settings</button><button id="play">▶ Play line</button></header>
<main><div><img src="/stream" alt="Live rat"><div id="words"></div></div>
<div><nav><button id="robot">Robot</button><button id="eye">Eye</button></nav>
<p>Eye is our taste, not a measurement.</p><div id="controls"></div>
</div></main>
<section><svg viewBox="0 0 1080 148" role="img" aria-label="Words and moves in seconds" id="score"></svg></section>
<footer><strong id="count"></strong><span id="note" role="status"></span><span id="time"></span></footer>
<script>
const {robot,eye,sliders,words}=${data};
const $=id=>document.getElementById(id), keys=Object.keys(sliders);
let settings={...robot}, delay, animation, endsAt=0, pending=0, revision=0;
const tokens=words.map(({word,weight})=>{
  const span=document.createElement('span'), small=document.createElement('small');
  small.textContent=weight.toFixed(2); span.append(word,small); $('words').append(span); return span;
});
for(const [key,dial] of Object.entries(sliders)){
  const label=document.createElement('label'), input=document.createElement('input'), out=document.createElement('output');
  Object.assign(input,{id:key,type:'range',min:dial.min,max:dial.max,step:dial.step}); out.id=key+'Value';
  input.oninput=()=>{settings[key]=input.valueAsNumber; update(true)};
  input.setAttribute('aria-label',dial.label);
  label.append(dial.label,out,input);
  if(dial.min<0){
    input.className='offset';
    const ends=document.createElement('span'); ends.className='ends';
    ends.innerHTML='<span>earlier</span><span>later</span>'; label.append(ends);
  }
  $('controls').append(label);
}
function update(play){
  for(const key of keys){
    const input=$(key); input.value=settings[key];
    const pct=50+50*settings[key]/sliders[key].max;
    input.style.setProperty('--a',Math.min(50,pct)+'%');
    input.style.setProperty('--b',Math.max(50,pct)+'%');
    const value=key==='wordShare'?Math.round(settings[key]*100)+'%':settings[key]+' ms';
    $(key+'Value').textContent=value; input.setAttribute('aria-valuetext',value);
  }
  for(const [id,preset] of Object.entries({robot,eye})) $(id).setAttribute('aria-pressed',keys.every(k=>settings[k]===preset[k]));
  clearTimeout(delay); const current=++revision;
  delay=setTimeout(()=>run(play,current),play?220:0);
}
function draw(plan){
  const chosen=new Set(plan.hands.map(m=>m.w));
  const skipped=new Set(plan.skipped);
  tokens.forEach((el,i)=>{
    el.classList.toggle('chosen',chosen.has(i));
    el.classList.toggle('skipped',skipped.has(i));
  });
  const svg=$('score'), x=t=>134+926*Math.max(0,t)/plan.duration;
  svg.replaceChildren();
  function add(tag,attrs){const el=document.createElementNS(svg.namespaceURI,tag); for(const [k,v] of Object.entries(attrs))el.setAttribute(k,v);svg.append(el);return el}
  for(let i=0;i<=plan.duration;i+=Math.ceil(plan.duration/12))add('text',{x:x(i),y:16,'text-anchor':'middle',fill:'#69635f'}).textContent=i+'s';
  ['Words','His left hand','His right hand','Head'].forEach((txt,i)=>{
    const y=41+i*30; add('text',{x:0,y:y+5}).textContent=txt;
    add('path',{d:'M134 '+y+' H1060',stroke:'#d4d0cb'});
  });
  for(const w of words){
    add('path',{d:'M'+x(w.start)+' 41 V140',stroke:'#aaa5a0','stroke-dasharray':'3 4'});
    add('circle',{cx:x(w.start),cy:41,r:3+w.weight*4,fill:'#302e30'}).appendChild(document.createElementNS(svg.namespaceURI,'title')).textContent=w.word;
  }
  for(const m of [...plan.hands,...plan.head]){
    const left=x(m.t-m.d); add('rect',{x:left,y:m.h===undefined?125:65+m.h*30,width:Math.max(2,x(m.t)-left),height:12,fill:m.h===undefined?'#60518f':'#cc126e'});
  }
  const cursor=add('path',{d:'M0 24 V144',stroke:'#201f22','stroke-width':2});
  return t=>cursor.setAttribute('transform','translate('+x(t)+' 0)');
}
async function run(play,current){
  if(play)pending++;
  try{
    const response=await fetch(play?'/play':'/plan',{method:'POST',body:JSON.stringify(settings)});
    if(!response.ok)throw Error(await response.text());
    const plan=await response.json(), start=performance.now();
    if(play)endsAt=start+plan.duration*1000;
    if(current!==revision)return;
    const cursor=draw(plan);
    $('count').textContent=plan.hands.length+' moves · '+plan.dropped+' dropped for stillness';
    $('note').textContent=''; cancelAnimationFrame(animation);
    function tick(){
      const t=play?Math.min(plan.duration,(performance.now()-start)/1000):0;
      cursor(t); $('time').textContent=t.toFixed(1)+' / '+plan.duration+' s';
      tokens.forEach((el,i)=>el.classList.toggle('now',play&&words[i].start<=t&&t<Math.min(words[i].start+.55,words[i+1]?.start??Infinity)));
      if(play&&t<plan.duration)animation=requestAnimationFrame(tick);
    }
    tick();
  }catch(error){$('note').textContent=error.message}
  finally{if(play)pending--}
}
$('play').onclick=()=>{clearTimeout(delay);run(true,++revision)};
for(const [id,preset] of Object.entries({robot,eye}))$(id).onclick=()=>{settings={...preset};update(true)};
$('copy').onclick=async()=>{
  const json=JSON.stringify(settings);
  try{await navigator.clipboard.writeText(json);$('note').textContent='Settings copied.'}catch{prompt('Copy these settings',json)}
};
addEventListener('pagehide',()=>{clearTimeout(delay);if(pending||performance.now()<endsAt)navigator.sendBeacon('/rest')});
update(false);
</script></html>`;
}
