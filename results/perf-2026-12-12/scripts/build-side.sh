#!/bin/sh
# build-side.sh SIDE SRC: build tla-mc at SRC, then the seven Examples checkers against it, into $AB/SIDE
S=/private/tmp/claude-503/s/871720436953/scratchpad
AB=$S/ab; B=$S/bench; SIDE=$1; SRC=$2
mkdir -p $AB/$SIDE
( cd $SRC && cargo build --release -q --target-dir $AB/$SIDE/tgt ) || exit 1
T=$AB/$SIDE/tgt/release/tla-mc
while read d mod cfg; do
  rm -rf $AB/$SIDE/gen/$cfg
  ( cd $B/Examples/specifications/$d && $T -lib $B/CommunityModules/modules -codegen $AB/$SIDE/gen/$cfg -config $cfg.cfg $mod.tla >/dev/null 2>$AB/$SIDE/gen-$cfg.err ) || { echo "codegen failed: $cfg"; cat $AB/$SIDE/gen-$cfg.err; exit 1; }
  ( cd $AB/$SIDE/gen/$cfg && CARGO_TARGET_DIR=$AB/$SIDE/gt cargo build --release -q 2>$AB/$SIDE/build-$cfg.err ) || { echo "build failed: $cfg"; tail -20 $AB/$SIDE/build-$cfg.err; exit 1; }
done <<LIST
SlushProtocol Slush SlushSmall
ewd998 EWD998PCal EWD998PCal
btree MCbtree MCbtree
CoffeeCan CoffeeCan CoffeeCan1000Beans
Bakery-Boulangerie MCBakery MCBakery
lamport_mutex MCLamportMutex MCLamportMutex
transaction_commit PaxosCommit PaxosCommit
LIST
ls $AB/$SIDE/gt/release | grep '^tlcgen-' | grep -v '\.d$' | tr '\n' ' '; echo
