#!/bin/bash
for p in $(pgrep -xf "bash stage3.sh"); do kill $p && echo "stopped stage script $p"; done
sleep 0.5; pgrep -a python3 | cut -c1-90
