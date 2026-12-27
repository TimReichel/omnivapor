// Nachgestelltes Steam: SharedJSContext öffnet das Hauptfenster als about:blank-Popup, dazu eine Shopseite mit strenger CSP.
const https=require('https'),fs=require('fs');const neu=fs.readFileSync('names','utf8').trim().split(' ')[1];
https.createServer({key:fs.readFileSync('k.pem'),cert:fs.readFileSync('c.pem')},(q,r)=>{
 const h=q.headers.host;r.setHeader('content-type','text/html');
 if(h.startsWith('store')||h.startsWith('checkout')){r.setHeader('content-security-policy',"default-src 'self'; script-src 'self'; style-src 'self'");return r.end(`<title>Shop</title><body>${'<p>Artikel</p>'.repeat(40)}`)}
 r.end(`<title>SharedJSContext</title><body><script>
 function auf(){const w=open('about:blank','m','width=900,height=600');w.document.title='Steam';w.document.body.innerHTML='<div class="${neu}">Bibliothek</div>'+'<p>Spiel</p>'.repeat(40);window.w=w}
 window.SteamClient={Browser:{RestartJSContext(){w.close();location.reload()}}};auf();if(!sessionStorage.x){sessionStorage.x=1;open('https://store.steampowered.com/app/1','s','width=500,height=500');open('https://checkout.steampowered.com/x','c','width=500,height=500')}</script>`)
}).listen(8443)
