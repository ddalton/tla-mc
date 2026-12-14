#!/bin/bash
# only while the 19-model comparison of A and P is the thing running
if pgrep -f "ab192.py 3 strict" > /dev/null; then
  for p in $(pgrep -xf "bash stage3b.sh"); do kill $p && echo "stopped stage script $p"; done
  sleep 0.5; setsid nohup bash stage4.sh > stage4.log 2>&1 < /dev/null &
  sleep 0.5; pgrep -a python3 | cut -c1-90; pgrep -af "bash stage" | cut -c1-60
else
  echo "NOT SWITCHED: the 19-model comparison is not running"; pgrep -a python3 | cut -c1-90
fi
