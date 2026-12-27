// node ev.js <part of the address> <expression> [world]
(async()=>{const [u,e,world]=process.argv.slice(2);const l=await(await fetch('http://127.0.0.1:8080/json/list')).json();
for(const p of l.filter(x=>x.type=='page'&&(u=='*'||x.url.includes(u)))){const w=new WebSocket(p.webSocketDebuggerUrl);await new Promise(r=>w.onopen=r);let i=0;const ctx=[];
const c=(m,q)=>new Promise(r=>{const id=++i;w.addEventListener('message',x=>{const d=JSON.parse(x.data);if(d.id==id)r(d.result??d.error)});w.send(JSON.stringify({id,method:m,params:q}))});
w.addEventListener('message',x=>{const d=JSON.parse(x.data);if(d.method=='Runtime.executionContextCreated')ctx.push(d.params.context)});await c('Runtime.enable',{});
const q={expression:e,awaitPromise:true,returnByValue:true};for(const C of world?ctx.filter(x=>x.name==world):[{}]){if(C.id)q.contextId=C.id;
const r=await c('Runtime.evaluate',q);console.log(p.url.slice(0,60),C.id??'','=>',r.exceptionDetails?.exception?.description?.slice(0,300)??JSON.stringify(r.result?.value??r))}}process.exit()})()
