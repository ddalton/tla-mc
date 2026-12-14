#!/bin/bash
# stop the stage script, not the run it started: the billion-state comparison goes on to its end
for p in $(pgrep -xf "bash runall.sh"); do kill $p && echo "stopped stage script $p"; done
sleep 0.5; pgrep -af "ab192.py" | cut -c1-90
