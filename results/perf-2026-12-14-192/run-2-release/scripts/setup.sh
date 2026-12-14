#!/bin/bash
# as ec2-user: toolchain; four sides' tla-mc (M = main 90cb4b0; P = 4aad2dd, main + the four perf commits;
# R = P + the release of memory between levels; RX = R, interval from TLAMC_RELEASE_MS, each call timed);
# flint at the gate's pin with the billion-state model's cfg; every side's checker for the 19 models and that one
set -x
cd /data
curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
source ~/.cargo/env
mkdir -p src out && for s in M P R RX; do tar xzf $s.tgz -C src; done
for s in M P R RX; do ( cd src/$s && cargo build --release -q > /data/build-$s.log 2>&1 ) & done
fetch() { mkdir -p $1 && git -C $1 init -q && git -C $1 remote add origin $2 && git -C $1 fetch -q --depth 1 origin $3 && git -C $1 checkout -q FETCH_HEAD; }
fetch /data/flint https://github.com/ddalton/flint cad362d940afc12b30fc9acd15bf03c00a6690eb
wait
cp /data/LeanP1Size3L3W3.cfg /data/flint/lean/formal/
for s in M P R RX; do src/$s/target/release/tla-mc -version; done
rustc --version; nproc; free -g | sed -n 2p; git -C /data/flint rev-parse HEAD
BUILD=$(python3 -c "
from models import SPECS
print(','.join(f'{s}:{m[2]}' for m in SPECS if m[3] in ('strict', 'big') for s in ('M', 'P', 'R', 'RX')))") python3 build.py 6 > out/build.out 2>&1
touch /data/SETUP-DONE
