#!/bin/bash
# as ec2-user: toolchain; three sides' tla-mc (A = main bb430ff, L = lockfree-seen-set dec616a,
# PL = perf-hash-alloc-view's four code commits on L); flint at the gate's pin; every checker; the new sides' tests
set -x
cd /data
curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
source ~/.cargo/env
mkdir -p src out && for s in A L PL; do tar xzf $s.tgz -C src; done
for s in A L PL; do ( cd src/$s && cargo build --release -q > /data/build-$s.log 2>&1 ) & done
fetch() { mkdir -p $1 && git -C $1 init -q && git -C $1 remote add origin $2 && git -C $1 fetch -q --depth 1 origin $3 && git -C $1 checkout -q FETCH_HEAD; }
fetch /data/flint https://github.com/ddalton/flint cad362d940afc12b30fc9acd15bf03c00a6690eb
sudo dnf -y -q install perf > /dev/null 2>&1 &
wait
for s in A L PL; do src/$s/target/release/tla-mc -version; done
rustc --version; nproc; free -g | sed -n 2p; git -C /data/flint rev-parse HEAD
# the checkers, and beside them the two new sides' own tests, before anything is timed
for s in L PL; do ( cd src/$s && cargo test --release 2>&1 | grep -E "^test result|FAILED|panicked" > /data/out/test-$s.out; echo "exit $?" >> /data/out/test-$s.out ) & done
python3 build.py 8 > out/build.out 2>&1
wait
sudo sysctl -q -w kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0
touch /data/SETUP-DONE
