cd /tmp/w7; T=${T:-40} bash start.sh; sleep 15
Q='JSON.stringify({...document.body.dataset,pl:document.documentElement.getAttribute("data-millennium-plugin"),outline:getComputedStyle(document.body).outlineWidth})'
node ev.js store "$Q"; node ev.js community "$Q"
node /tmp/p5/ev.js "(()=>{const p=open('about:blank','main','width=900,height=600');p.document.title='Main window';for(const l of document.querySelectorAll('link[rel=stylesheet]')){const k=p.document.createElement('link');k.rel='stylesheet';k.href=l.href;p.document.head.append(k)}g_PopupManager.GetExistingPopup=n=>n=='SP Desktop_uid0'?{window:p}:undefined;return 1})()"
echo -n probe > /tmp/h/PW/open-panel; sleep 2
node ev.js 'about' "document.body.innerText"
echo -n achievement-groups > /tmp/h/PW/open-panel; sleep 4
node ev.js 'about' "document.body.innerText"; node shot.js "Main window" /tmp/w7/panel.png
# switch csstats off: the page has to reload cleanly
sed -i 's/"leetify-extension", //' /tmp/h/PW/config.json; sleep 4; node ev.js community "$Q+document.querySelectorAll('.leetify-extension-container').length"
wait; cat /tmp/h/PW/status.json; echo; echo AFTER QUITTING; node ev.js community "$Q"
