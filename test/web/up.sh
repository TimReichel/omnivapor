pkill -f remote-debugging-port=8080; pkill -f w7/real.js; sleep 1; cd /tmp/t; rm -rf prof
nohup node /tmp/w7/real.js >/tmp/w7/real.log 2>&1 &
nohup timeout 900 bash /tmp/w7/chrome.sh >/tmp/w7/chrome.log 2>&1 &
sleep ${1:-9}
