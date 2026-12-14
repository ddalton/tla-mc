# (dir, module, cfg, kind): flint at cad362d9. big = run to the end, compared level by level as well.
# LeanP1Size3L3W3.cfg is LeanP1Holds1p3b.cfg with Writers {A, B, C}, MaxMint 3, MaxUI 1, MaxBarriers 2,
# MaxRestarts 0, MaxSyncs 0, MaxCopies 1: level L3 of flint's lean/formal/results/2026-10-05-ec2/size3-mac/ladder.sh
SPECS = [
    ("lean/formal", "LeanRefine", "LeanRefineProbe", "strict"),
    ("lean/formal", "LeanP1", "LeanP1Size3L3W3", "big"),
]
