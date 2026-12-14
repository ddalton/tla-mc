#!/bin/bash
# tla-mc at 192 cores, 2026-12-14: setup only; the runs are started over ssh
shutdown -h +120
sysctl -w vm.max_map_count=16777216
exec > /var/log/tlamc-setup.log 2>&1
set -x
dnf -y install gcc git python3 tar gzip
mkdir -p /data && chown ec2-user:ec2-user /data
touch /data/ROOT-DONE
