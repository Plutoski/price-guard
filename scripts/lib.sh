# shellcheck shell=bash
# Shared helpers for the deploy scripts. Source it after setting NETWORK, KEY and LOG_DIR.

log() { printf '\n\033[1;36m▶ %s\033[0m\n' "$*"; }

# Helpers store results in globals (never call them inside $(...): a subshell would
# lose LAST_TX). RUN_OUT = stdout of the last command, LAST_TX = last tx hash it logged.
RUN_OUT=""
LAST_TX=""
run() { # run <log-name> <command...>
  local name="$1"; shift
  local logfile="$LOG_DIR/$name"
  if ! "$@" >"$logfile.out" 2>"$logfile.err"; then
    echo "✖ $name failed:" >&2
    cat "$logfile.err" >&2
    exit 1
  fi
  RUN_OUT="$(cat "$logfile.out")"
  # Prefer lines the CLI labels as a transaction; fall back to any 64-hex string.
  LAST_TX="$(grep -iE 'transaction|signing' "$logfile.err" | grep -oE '\b[0-9a-f]{64}\b' | tail -1 || true)"
  [ -n "$LAST_TX" ] || LAST_TX="$(grep -oE '\b[0-9a-f]{64}\b' "$logfile.err" | tail -1 || true)"
}

invoke() { # invoke <log-name> <contract-id> -- <fn> [args...]
  local name="$1" id="$2"; shift 2
  run "$name" stellar contract invoke --id "$id" --source "$KEY" --network "$NETWORK" "$@"
}

DEPLOYED=""
deploy() { # deploy <log-name> <wasm-path> [--salt <hex>] [-- constructor args...]   -> DEPLOYED, LAST_TX
  local name="$1" wasm="$2"; shift 2
  run "$name" stellar contract deploy --wasm "$wasm" --source "$KEY" --network "$NETWORK" "$@"
  DEPLOYED="$(tail -1 <<<"$RUN_OUT")"
  echo "$name: $DEPLOYED (tx $LAST_TX)"
}

fund_account() { # creates and funds a throwaway account for $KEY   -> ADMIN
  log "Creating and funding $NETWORK account '$KEY'"
  stellar keys generate "$KEY" --network "$NETWORK" --fund --overwrite >/dev/null 2>&1 || \
    stellar keys fund "$KEY" --network "$NETWORK"
  ADMIN="$(stellar keys address "$KEY")"
  echo "admin: $ADMIN"
}
