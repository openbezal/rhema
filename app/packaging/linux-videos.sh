#!/usr/bin/env bash
# Plays the test videos over and over for some minutes. One that sticks is stopped, after printing
# what each of its threads was waiting for.
#
#   packaging/linux-videos.sh [minutes]
set -euo pipefail

minutes=${1:-12}
sudo apt-get install -y --no-install-recommends gdb >/dev/null
echo 0 | sudo tee /proc/sys/kernel/yama/ptrace_scope >/dev/null
test=$(cargo test -p rhema-output --lib --no-run --message-format=json | jq -r 'select(.executable != null and .target.name == "rhema_output") | .executable' | tail -1)
end=$((SECONDS + minutes * 60))
out=$(mktemp -d)

play() {
  local rounds=0 stuck=0
  while ((SECONDS < end)); do
    (cd crates/rhema-output && exec "$test" --test-threads=1 a_video_plays_every_frame) >"$out/$1.txt" 2>&1 &
    local pid=$! began=$SECONDS
    while kill -0 $pid 2>/dev/null && ((SECONDS - began < 90)); do sleep 0.2; done
    if kill -0 $pid 2>/dev/null; then
      stuck=$((stuck + 1))
      gdb -p $pid -batch -ex "set pagination off" -ex "thread apply all bt 40" >"$out/stuck-$1-$stuck.txt" 2>/dev/null || true
      kill -9 $pid
    fi
    wait $pid 2>/dev/null || { [[ -e $out/stuck-$1-$stuck.txt ]] || cat "$out/$1.txt"; }
    rounds=$((rounds + 1))
  done
  echo "$1: $rounds rounds, $stuck stuck" | tee "$out/done-$1"
}

for n in 1 2 3; do play $n & done
wait
for f in "$out"/stuck-*; do
  [[ -e $f ]] || { echo "nothing stuck"; exit 0; }
  echo "=== $f"
  cat "$f"
done
exit 1
