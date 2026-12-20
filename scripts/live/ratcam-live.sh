#!/bin/sh
# One-command control for the live rat webcam on a Mac running OBS.
#
#   ratcam-live.sh start      renderer (MJPEG on 127.0.0.1:$PORT, control socket) + voice tap, each
#                             supervised (restart on exit; 5 quick deaths -> OBS back to `still`)
#   ratcam-live.sh stop       stop both; if OBS is on "RatCam Live" it goes back to "Scene" first
#   ratcam-live.sh status     pids, fps, CPU
#   ratcam-live.sh obs-setup  add scene "RatCam Live" + Media Source "ratcam-live-media" (not made live)
#   ratcam-live.sh live       OBS program scene -> "RatCam Live"
#   ratcam-live.sh still      OBS program scene -> "Scene" (the still picture)
#   ratcam-live.sh obs-remove delete the scene and the source
#   ratcam-live.sh shot FILE  OBS GetSourceScreenshot of "ratcam-live" -> PNG
#
# Layout: $HOME_DIR/bin/ratcam, $HOME_DIR/data (data root), this script, obsws.py, voice_tap.py.
set -eu
HOME_DIR=$(cd "$(dirname "$0")" && pwd)
PORT=${RATCAM_LIVE_PORT:-8787}
SIZE=${RATCAM_LIVE_SIZE:-1280x720}
FPS=${RATCAM_LIVE_FPS:-30}
RUN="$HOME_DIR/run"
LOG="$HOME_DIR/logs"
mkdir -p "$RUN" "$LOG"

alive() { [ -f "$RUN/$1.pid" ] && kill -0 "$(cat "$RUN/$1.pid")" 2>/dev/null; }

case "${1:-status}" in
start)
  for p in renderer voice; do
    if alive $p; then echo "$p already running (supervisor pid $(cat "$RUN/$p.pid"))"; continue; fi
    nohup sh "$0" _supervise $p >>"$LOG/$p.log" 2>&1 </dev/null &
    echo $! >"$RUN/$p.pid"
    sleep 1
  done
  sleep 1
  curl -fsS "http://127.0.0.1:$PORT/status"; echo
  ;;
_supervise)
  # Restart on exit. Five quick deaths in a row: put OBS back on the still picture and give up.
  trap 'kill $child 2>/dev/null; exit 0' TERM INT
  fails=0
  while :; do
    t0=$(date +%s)
    case "$2" in
      renderer) nice -n 5 "$HOME_DIR/bin/ratcam" live --data-dir "$HOME_DIR/data" --size "$SIZE" --fps "$FPS" --port "$PORT" & ;;
      voice) python3 -u "$HOME_DIR/voice_tap.py" & ;;
    esac
    child=$!
    wait $child || true
    echo "$(date '+%F %T') $2 exited; restarting"
    if [ $(( $(date +%s) - t0 )) -lt 20 ]; then fails=$((fails + 1)); else fails=0; fi
    if [ "$fails" -ge 5 ]; then
      [ "$2" = renderer ] && python3 "$HOME_DIR/obsws.py" still || true
      echo "$2 keeps dying; supervisor gave up"; exit 1
    fi
    sleep 1
  done
  ;;
stop)
  python3 "$HOME_DIR/obsws.py" still-if-live || true
  for p in voice renderer; do
    if alive $p; then kill "$(cat "$RUN/$p.pid")"; echo "stopped $p"; fi
    rm -f "$RUN/$p.pid"
  done
  ;;
status)
  for p in renderer voice; do
    if alive $p; then pgrep -P "$(cat "$RUN/$p.pid")" | while read c; do ps -o pid=,%cpu=,rss=,command= -p "$c" | cut -c1-110; done; else echo "$p: not running"; fi
  done
  curl -fsS "http://127.0.0.1:$PORT/status" 2>/dev/null && echo || true
  ;;
obs-setup) python3 "$HOME_DIR/obsws.py" setup "http://127.0.0.1:$PORT/" ;;
live) python3 "$HOME_DIR/obsws.py" live ;;
still) python3 "$HOME_DIR/obsws.py" still ;;
obs-remove) python3 "$HOME_DIR/obsws.py" remove ;;
shot) python3 "$HOME_DIR/obsws.py" shot ratcam-live-media "${2:?file}" ;;
*) sed -n '2,14p' "$0"; exit 2 ;;
esac
