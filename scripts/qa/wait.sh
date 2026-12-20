#!/bin/bash
# wait.sh <segundos> — espera (o agy nega `sleep` direto). Máx. 600 s.
s=${1:-5}; [ "$s" -gt 600 ] && s=600; sleep "$s"; echo "esperou ${s}s"
