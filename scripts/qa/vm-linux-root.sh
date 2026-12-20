#!/bin/bash
# vm-linux-root.sh "<comando>": roda como ROOT na VM chronos-linux pelo agente QEMU (só o Claude; VM de teste). Usado para atualizar o Guard/bundle.
V="virsh -c qemu:///system"
CMD=$(python3 -c 'import json,sys;print(json.dumps(sys.argv[1]))' "$1")
R=$($V qemu-agent-command chronos-linux "{\"execute\":\"guest-exec\",\"arguments\":{\"path\":\"/bin/bash\",\"arg\":[\"-c\",$CMD],\"capture-output\":true}}") || exit 1
PID=$(echo "$R" | python3 -c "import sys,json;print(json.load(sys.stdin)['return']['pid'])")
for i in $(seq 300); do S=$($V qemu-agent-command chronos-linux "{\"execute\":\"guest-exec-status\",\"arguments\":{\"pid\":$PID}}"); echo "$S" | grep -q '"exited":true' && break; sleep 2; done
echo "$S" | python3 -c '
import sys,json,base64
r=json.load(sys.stdin)["return"]
print("exit",r.get("exitcode"))
for k in ("out-data","err-data"):
    if k in r: print(base64.b64decode(r[k]).decode(errors="replace")[-3000:])'
