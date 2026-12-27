# Omnivapor wird hart beendet und neu gestartet, während Steam weiterläuft. Beide Aufrufe müssen danach antworten.
cd /tmp/w7; NUR=1 bash t.sh
R='Promise.race([MILLENNIUM_API.callable("pruefer","Hallo")({wer:"Test"}).catch(String),new Promise(r=>setTimeout(()=>r("KEINE ANTWORT"),3000))])'
for i in 1 2; do
  /root/omnivapor/target/debug/omnivapor --hintergrund --headless 40 --steam-dir /tmp/h/ab --config-dir /tmp/h/PA & P=$!
  sleep 14; echo "Start $i"
  node /tmp/p5/ev.js "$R"; node ev.js community "window.top===window?$R:'rahmen'" sidecar | grep -v rahmen
  kill -9 $P; wait $P 2>/dev/null; sleep 1
done
