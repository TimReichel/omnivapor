// Lädt Steams echte Oberflächenmodule mit einem Platzhalter für SteamClient.
const https=require('https'),fs=require('fs'),path=require('path');const R='/tmp/realui';
const stub=`<script>(()=>{const mk=(n)=>new Proxy(function(){},{get:(t,k)=>k===Symbol.toPrimitive?()=>'':k==='then'?undefined:k==='prototype'?t.prototype:(t[k]??=mk(n+'.'+String(k))),apply:()=>{const r={unregister(){},Unregister(){}};return /Register|On[A-Z]/.test(n)?r:new Promise(()=>{})}});window.SteamClient=mk('SteamClient')})()</script>`;
https.createServer({key:fs.readFileSync('/tmp/t/k.pem'),cert:fs.readFileSync('/tmp/t/c.pem')},(q,r)=>{
 const h=q.headers.host;if(!h.startsWith('steamloop')){r.setHeader('content-type','text/html');
 r.setHeader('content-security-policy',"default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src * data:");
 if(q.url.includes('xml=1'))return r.end('<profile/>');
 return r.end(`<title>Shop</title><body><script>window.g_rgProfileData={steamid:"76561197960287930"};window.__anfang=typeof __private_millennium_ffi_do_not_use__</script><div class="rightcol game_meta_data"><div class="block responsive_apppage_details_left game_details">d</div></div><div class="profile_rightcol"><div>1</div><div>2</div></div><iframe src="/rahmen"></iframe>`)}
 let p=decodeURIComponent(q.url.split('?')[0]);if(p=='/')p='/index.html';p=p.replace(/^\/steamui/,'');const f=path.join(R,p);
 if(!f.startsWith(R)||!fs.existsSync(f)){r.statusCode=404;return r.end()}
 r.setHeader('content-type',{'.js':'text/javascript','.css':'text/css','.html':'text/html'}[path.extname(f)]||'text/plain');
 let b=fs.readFileSync(f);if(p=='/index.html')b=b.toString().replace(/<head[^>]*>/,m=>m+'<title>SharedJSContext</title>'+stub);r.end(b)}).listen(8443)
