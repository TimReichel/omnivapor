// Reads the state of every page, independently of Omnivapor.
const current=require('fs').readFileSync('/tmp/t/names','utf8').trim().split(' ')[1];
(async()=>{for(const p of await(await fetch('http://127.0.0.1:8080/json/list')).json()){if(p.type!='page')continue;
const w=new WebSocket(p.webSocketDebuggerUrl);await new Promise(r=>w.onopen=r);
const e=process.argv[2]&&p.title==process.argv[2]?process.argv[3]:`JSON.stringify({mark:window.__sidecar||'',body:getComputedStyle(document.body).color,js:(window.__sidecarJs||'').slice(0,4),ran:window.ran||'',outline:getComputedStyle(document.body).outlineWidth,cls:(x=>x&&getComputedStyle(x).color)(document.querySelector('[class="${current}"]')),h:document.body.scrollHeight,sheets:document.adoptedStyleSheets.length})`;
w.send(JSON.stringify({id:1,method:'Runtime.evaluate',params:{expression:e}}));const m=await new Promise(r=>w.onmessage=x=>r(JSON.parse(x.data)));console.log(p.title,m.result.result.value);w.close()}})()
