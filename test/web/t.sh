cd /tmp/w7; bash up.sh 7
node /tmp/p5/ev.js "App.BFinishedInitBeforeLogin=()=>true;App.WaitForServicesInitialized=async()=>true;open('https://store.steampowered.com/app/620/Portal/','s','width=700,height=500');open('https://steamcommunity.com/id/test','c','width=700,height=500');open('https://store.steampowered.com/login/?x','l','width=300,height=300');1"
rm -f /tmp/h/PW/status.json
timeout 60 /root/omnivapor/target/debug/omnivapor --hintergrund --headless ${T:-30} --steam-dir /tmp/h/web --config-dir /tmp/h/PW & 
