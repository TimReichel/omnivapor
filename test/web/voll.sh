cd /tmp/w7; T=${T:-40} bash t.sh; sleep 15
Q='JSON.stringify({...document.body.dataset,pl:document.documentElement.getAttribute("data-millennium-plugin"),rand:getComputedStyle(document.body).outlineWidth})'
node ev.js store "$Q"; node ev.js community "$Q"
node /tmp/p5/ev.js "(()=>{const p=open('about:blank','haupt','width=900,height=600');p.document.title='Hauptfenster';for(const l of document.querySelectorAll('link[rel=stylesheet]')){const k=p.document.createElement('link');k.rel='stylesheet';k.href=l.href;p.document.head.append(k)}g_PopupManager.GetExistingPopup=n=>n=='SP Desktop_uid0'?{window:p}:undefined;return 1})()"
echo -n pruefer > /tmp/h/PW/einstellungen; sleep 2
node ev.js 'about' "document.body.innerText"
echo -n achievement-groups > /tmp/h/PW/einstellungen; sleep 4
node ev.js 'about' "document.body.innerText"; node shot.js Hauptfenster /tmp/w7/panel.png
# ausschalten: csstats weg, Seite muss sauber neu laden
sed -i 's/"leetify-extension", //' /tmp/h/PW/config.json; sleep 4; node ev.js community "$Q+document.querySelectorAll('.leetify-extension-container').length"
wait; cat /tmp/h/PW/status.json; echo; echo NACH ENDE; node ev.js community "$Q"
