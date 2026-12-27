# Omnivapor is killed and restarted while Steam keeps running. Both calls have to answer afterwards.
cd /tmp/w7; bash start.sh
R='Promise.race([MILLENNIUM_API.callable("probe","Hello")({who:"Test"}).catch(String),new Promise(r=>setTimeout(()=>r("NO ANSWER"),3000))])'
for i in 1 2; do
  /root/omnivapor/target/debug/omnivapor --background --headless 40 --steam-dir /tmp/h/ab --config-dir /tmp/h/PA & P=$!
  sleep 14; echo "Start $i"
  node /tmp/p5/ev.js "$R"; node ev.js community "window.top===window?$R:'frame'" sidecar | grep -v frame
  kill -9 $P; wait $P 2>/dev/null; sleep 1
done
