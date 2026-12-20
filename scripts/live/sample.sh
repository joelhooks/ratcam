#!/bin/sh
# usage: sample.sh N  -> N samples, 30 s apart
n=${1:-20}
for i in $(seq 1 "$n"); do
  p=$(pgrep -x ratcam | head -1)
  c=$(ps -o %cpu= -p "$p" | tr -d ' ')
  s=$(curl -s http://127.0.0.1:8787/status | python3 -c 'import json,sys;j=json.load(sys.stdin)["stats"];print("fps=%.2f render_ms=%.1f enc_ms=%.1f clients=%d frames=%d" % (j["fps"],j["render_ms"],j["encode_ms"],j["clients"],j["frames"]))')
  echo "$(date +%T) pid=$p cpu=$c $s load1=$(sysctl -n vm.loadavg | cut -d' ' -f2)"
  sleep 30
done
