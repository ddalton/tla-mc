#!/bin/bash
# as ec2-user: toolchain; three sides' tla-mc (A = bb430ff, 0.4.2's code; M = main 90cb4b0; F = bcd1d0e, main + #22);
# flint at the gate's pin with the billion-state model's cfg; the four checkers
set -x
cd /data
curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
source ~/.cargo/env
mkdir -p src out && for s in A M F; do tar xzf $s.tgz -C src; done
for s in A M F; do ( cd src/$s && cargo build --release -q > /data/build-$s.log 2>&1 ) & done
fetch() { mkdir -p $1 && git -C $1 init -q && git -C $1 remote add origin $2 && git -C $1 fetch -q --depth 1 origin $3 && git -C $1 checkout -q FETCH_HEAD; }
fetch /data/flint https://github.com/ddalton/flint cad362d940afc12b30fc9acd15bf03c00a6690eb
wait
cp /data/LeanP1Size3L3W3.cfg /data/flint/lean/formal/
for s in A M F; do src/$s/target/release/tla-mc -version; done
rustc --version; nproc; free -g | sed -n 2p; git -C /data/flint rev-parse HEAD
BUILD=A:LeanP1Size3L3W3,F:LeanP1Size3L3W3,M:LeanRefineProbe,F:LeanRefineProbe python3 build.py 32 > out/build.out 2>&1
touch /data/SETUP-DONE
