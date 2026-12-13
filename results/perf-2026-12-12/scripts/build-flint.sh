#!/bin/sh
# build-flint.sh SIDE: the side's compiled checkers for a few of flint's slower gate models, into $AB/SIDE/fbin
S=/private/tmp/claude-503/s/871720436953/scratchpad
AB=$S/ab; F=$S/flint; SIDE=$1
T=$AB/$SIDE/tgt/release/tla-mc
mkdir -p $AB/$SIDE/fbin
while read d mod cfg; do
  rm -rf $AB/$SIDE/fgen/$cfg
  ( cd $F/$d && $T -codegen $AB/$SIDE/fgen/$cfg -config $cfg.cfg $mod.tla >/dev/null 2>$AB/$SIDE/fgen-$cfg.err ) || { echo "codegen failed: $cfg"; tail -3 $AB/$SIDE/fgen-$cfg.err; continue; }
  ( cd $AB/$SIDE/fgen/$cfg && CARGO_TARGET_DIR=$AB/$SIDE/gt cargo build --release -q 2>$AB/$SIDE/fbuild-$cfg.err ) || { echo "build failed: $cfg"; tail -20 $AB/$SIDE/fbuild-$cfg.err; continue; }
  name=$(grep '^name' $AB/$SIDE/fgen/$cfg/Cargo.toml | head -1 | sed 's/.*"\(.*\)".*/\1/')
  cp $AB/$SIDE/gt/release/$name $AB/$SIDE/fbin/$cfg && echo "built $SIDE $cfg ($name)"
done <<LIST
formal FlintTierSession FlintTierSession
formal FlintReplication FlintReplicationBounceRaceFixed
lean/formal LeanSubtree LeanImmutableSyncQueueShippedInvs
lean/formal LeanSubtree LeanBarrierLeaseSameBytesVerified
LIST
