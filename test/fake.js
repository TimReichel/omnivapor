// A mock Steam: SharedJSContext opens the main window as an about:blank popup, plus a store page with a strict CSP.
const https=require('https'),fs=require('fs');const current=fs.readFileSync('names','utf8').trim().split(' ')[1];
https.createServer({key:fs.readFileSync('k.pem'),cert:fs.readFileSync('c.pem')},(q,r)=>{
 const h=q.headers.host;r.setHeader('content-type','text/html');
 if(h.startsWith('store')||h.startsWith('checkout')){r.setHeader('content-security-policy',"default-src 'self'; script-src 'self'; style-src 'self'");return r.end(`<title>Store</title><body>${'<p>Item</p>'.repeat(40)}`)}
 r.end(`<title>SharedJSContext</title><body><script>
 function show(){const w=open('about:blank','m','width=900,height=600');w.document.title='Steam';w.document.body.innerHTML='<div class="${current}">Library</div>'+'<p>Game</p>'.repeat(40);window.w=w}
 window.SteamClient={Browser:{RestartJSContext(){w.close();location.reload()}}};show();if(!sessionStorage.x){sessionStorage.x=1;open('https://store.steampowered.com/app/1','s','width=500,height=500');open('https://checkout.steampowered.com/x','c','width=500,height=500')}</script>`)
}).listen(8443)
