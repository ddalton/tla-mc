#!/bin/bash
# as ec2-user: toolchain, the two sides' tla-mc (A = main bb430ff, B = branch 23ca90b), flint at the gate's pin
set -x
cd /data
curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
source ~/.cargo/env
mkdir -p src && tar xzf A.tgz -C src && tar xzf B.tgz -C src
( cd src/A && cargo build --release -q > /data/build-A.log 2>&1 ) &
( cd src/B && cargo build --release -q > /data/build-B.log 2>&1 ) &
fetch() { mkdir -p $1 && git -C $1 init -q && git -C $1 remote add origin $2 && git -C $1 fetch -q --depth 1 origin $3 && git -C $1 checkout -q FETCH_HEAD; }
fetch /data/flint https://github.com/ddalton/flint cad362d940afc12b30fc9acd15bf03c00a6690eb
wait
src/A/target/release/tla-mc -version; src/B/target/release/tla-mc -version
rustc --version; nproc; free -g | head -2
git -C /data/flint rev-parse HEAD
touch /data/SETUP-DONE
