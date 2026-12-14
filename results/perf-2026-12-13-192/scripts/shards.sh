#!/bin/bash
# a test, not a fix: both sides with 16384 seen-set shards instead of 1024 (C = branch, D = main), on two models
source ~/.cargo/env; cd /data
for p in "B C" "A D"; do set -- $p
  rm -rf src/$2; cp -r src/$1 src/$2; rm -rf src/$2/target
  sed -i 's/^const SHARDS: usize = 1024;/const SHARDS: usize = 16384;/; s/(fp >> 54) as usize % SHARDS/(fp >> 50) as usize % SHARDS/' src/$2/src/store.rs
  grep -c "16384\|>> 50" src/$2/src/store.rs
  ( cd src/$2 && cargo build --release -q > /data/build-$2.log 2>&1 ) &
done; wait
for s in C D; do for m in "FlintReplication FlintReplicationBounceRaceFixed" "FlintExtents FlintExtentsCommit"; do set -- $m
  ( gen=/data/ab/$s/fgen/$2; mkdir -p /data/ab/$s/fbin; rm -rf $gen
    ( cd /data/flint/formal && /data/src/$s/target/release/tla-mc -codegen $gen -config $2.cfg $1.tla > /dev/null 2>&1 )
    ( cd $gen && CARGO_TARGET_DIR=/data/ab/$s/gt/$2 cargo build --release -q 2>/data/build-$s-$2.log )
    name=$(grep '^name' $gen/Cargo.toml | head -1 | sed 's/.*"\(.*\)".*/\1/'); cp /data/ab/$s/gt/$2/release/$name /data/ab/$s/fbin/$2 && echo "built $s $2" ) &
done; done; wait
R='^(FlintReplicationBounceRaceFixed|FlintExtentsCommit)$'
echo "== branch: 1024 shards (B) against 16384 (C)" > out/shards.out
SIDES=B,C python3 ab192.py 5 strict "$R" >> out/shards.out 2>&1
echo "== main: 1024 shards (A) against 16384 (D)" >> out/shards.out
SIDES=A,D python3 ab192.py 5 strict "$R" >> out/shards.out 2>&1
echo "== 16384 shards: main (D) against branch (C)" >> out/shards.out
SIDES=D,C python3 ab192.py 5 strict "$R" >> out/shards.out 2>&1
echo "SHARDS DONE $(date -u +%T)" >> out/shards.out
