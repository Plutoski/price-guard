#!/usr/bin/env bash
# Deploy Price Guard to Stellar testnet and run the attack scenarios.
#
# Needs: stellar CLI (v23+), built WASM in target/wasm32v1-none/release/, jq.
# Output: deployments/testnet.json  (contract IDs, scenario results, tx hashes)
#
# Usage:  ./scripts/deploy-testnet.sh
set -euo pipefail

NETWORK="testnet"
KEY="${DEPLOYER_KEY_NAME:-price-guard-deployer}"
WASM_DIR="target/wasm32v1-none/release"
OUT="deployments/testnet.json"
LOG_DIR="deployments/logs"
mkdir -p "$(dirname "$OUT")" "$LOG_DIR"

# --- Real oracle sources on testnet (see docs/ORACLES.md for where these come from)
REFLECTOR_CEX="CCYOZJCOPG34LLQQ7N24YXBM7LL62R7ONMZ3G6WZAAYPB5OYKOMJRN63"   # Reflector external CEX/DEX feed
REDSTONE_BTC="CA4ANRUJLWRNEY6JT46LP2O7YM2R7HJWYWWIQUPW3WQEYXTV7GHIPC3L"    # RedStone BTC/USD feed
CHAINLINK_PROXY="CBUF6IADAWPWIDWRTHJNINKXHG2UTIQ6TU2F2HRAXWAI7OT3KJPKK6O4" # Chainlink Data Feeds proxy
CHAINLINK_BTC_ID="01a0b4d920000332000000000000000000000000000000000000000000000000"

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
deploy() { # deploy <log-name> <wasm> [-- constructor args...]   -> DEPLOYED, LAST_TX
  local name="$1" wasm="$2"; shift 2
  run "$name" stellar contract deploy --wasm "$WASM_DIR/$wasm" --source "$KEY" --network "$NETWORK" "$@"
  DEPLOYED="$(tail -1 <<<"$RUN_OUT")"
  echo "$name: $DEPLOYED (tx $LAST_TX)"
}

# ---------------------------------------------------------------- account
log "Creating and funding testnet account '$KEY'"
stellar keys generate "$KEY" --network "$NETWORK" --fund --overwrite >/dev/null 2>&1 || \
  stellar keys fund "$KEY" --network "$NETWORK"
ADMIN="$(stellar keys address "$KEY")"
echo "admin: $ADMIN"

BTC='{"Other":"BTC"}'

# ---------------------------------------------------------------- live guard
log "Deploying LIVE guard (Reflector + RedStone + Chainlink, BTC/USD)"
LIVE_CONFIG=$(jq -nc \
  --arg r "$REFLECTOR_CEX" --arg rs "$REDSTONE_BTC" --arg cl "$CHAINLINK_PROXY" --arg id "$CHAINLINK_BTC_ID" '
  { sources: [ {source: {Sep40: [$r, {Other: "BTC"}]}, max_age: 900},
               {source: {RedStoneFeed: $rs}, max_age: 7200},
               {source: {Chainlink: [$cl, $id]}, max_age: 7200} ],
    max_future_drift: 120, max_deviation_bps: 200, min_sources: 2, decimals: 14 }')
deploy live_guard price_guard.wasm -- --admin "$ADMIN" --config "$LIVE_CONFIG"
LIVE_GUARD="$DEPLOYED"; LIVE_GUARD_TX="$LAST_TX"
deploy live_demo lending_demo.wasm -- --guard "$LIVE_GUARD" --ltv_bps 5000
LIVE_DEMO="$DEPLOYED"; LIVE_DEMO_TX="$LAST_TX"

log "Deploying LIVE Guard Oracle (SEP-40 drop-in, BTC -> live guard)"
deploy live_oracle guard_oracle.wasm -- --admin "$ADMIN" --decimals 7 --base '{"Other":"USD"}'
LIVE_ORACLE="$DEPLOYED"; LIVE_ORACLE_TX="$LAST_TX"
invoke live_oracle_map "$LIVE_ORACLE" -- set_feed --asset "$BTC" --guard "$LIVE_GUARD"
LIVE_ORACLE_MAP_TX="$LAST_TX"

log "Freezing the live guard and oracle: from here nobody can change what they trust"
invoke live_guard_freeze "$LIVE_GUARD" -- freeze; LIVE_GUARD_FREEZE_TX="$LAST_TX"
invoke live_oracle_freeze "$LIVE_ORACLE" -- freeze; LIVE_ORACLE_FREEZE_TX="$LAST_TX"
invoke live_guard_is_frozen "$LIVE_GUARD" -- is_frozen; LIVE_GUARD_FROZEN="$RUN_OUT"
invoke live_oracle_is_frozen "$LIVE_ORACLE" -- is_frozen; LIVE_ORACLE_FROZEN="$RUN_OUT"
if [ "$LIVE_GUARD_FROZEN" != "true" ] || [ "$LIVE_ORACLE_FROZEN" != "true" ]; then
  echo "✖ live guard or oracle did not freeze" >&2
  exit 1
fi

log "Reading live report"
invoke live_report "$LIVE_GUARD" -- report
LIVE_REPORT="$RUN_OUT"
jq . <<<"$LIVE_REPORT"

log "Live SEP-40 read: lastprice(BTC) through Guard Oracle"
invoke live_lastprice "$LIVE_ORACLE" -- lastprice --asset "$BTC"
LIVE_LASTPRICE="${RUN_OUT:-null}"
echo "$LIVE_LASTPRICE"

log "Live quote: borrow against 1 BTC"
invoke live_quote "$LIVE_DEMO" -- quote --borrower "$ADMIN" --collateral 10000000
LIVE_QUOTE="$RUN_OUT"; LIVE_QUOTE_TX="$LAST_TX"
echo "$LIVE_QUOTE (tx $LIVE_QUOTE_TX)"

# ---------------------------------------------------------------- demo guard (mock oracles)
log "Deploying 3 mock oracles + DEMO guard + lending demo"
deploy mock1 mock_oracle.wasm -- --admin "$ADMIN" --decimals 14; M1="$DEPLOYED"
deploy mock2 mock_oracle.wasm -- --admin "$ADMIN" --decimals 14; M2="$DEPLOYED"
deploy mock3 mock_oracle.wasm -- --admin "$ADMIN" --decimals 14; M3="$DEPLOYED"
DEMO_CONFIG=$(jq -nc --arg a "$M1" --arg b "$M2" --arg c "$M3" '
  { sources: [ $a, $b, $c | {source: {Sep40: [., {Other: "BTC"}]}, max_age: 600} ],
    max_future_drift: 60, max_deviation_bps: 200, min_sources: 2, decimals: 14 }')
deploy demo_guard price_guard.wasm -- --admin "$ADMIN" --config "$DEMO_CONFIG"; DEMO_GUARD="$DEPLOYED"
deploy demo_lending lending_demo.wasm -- --guard "$DEMO_GUARD" --ltv_bps 5000; DEMO_LENDING="$DEPLOYED"
deploy demo_oracle guard_oracle.wasm -- --admin "$ADMIN" --decimals 7 --base '{"Other":"USD"}'; DEMO_ORACLE="$DEPLOYED"
invoke demo_oracle_map "$DEMO_ORACLE" -- set_feed --asset "$BTC" --guard "$DEMO_GUARD"

E14="00000000000000"
TXS="[]"
set_price() { # set_price <log> <oracle> <usd> <timestamp>   (appends tx to TXS)
  invoke "$1" "$2" -- set_price --asset "$BTC" --price "$3$E14" --timestamp "$4"
  TXS=$(jq -c --arg t "$LAST_TX" '. + [$t]' <<<"$TXS")
}
clear_price() { # clear_price <log> <oracle>
  invoke "$1" "$2" -- clear_price --asset "$BTC"
  TXS=$(jq -c --arg t "$LAST_TX" '. + [$t]' <<<"$TXS")
}

SCENARIOS="[]"
scenario() { # scenario <id> <title> <expect>   (quotes, records, resets TXS)
  invoke "$1_lastprice" "$DEMO_ORACLE" -- lastprice --asset "$BTC"
  local view="${RUN_OUT:-null}"
  invoke "$1_quote" "$DEMO_LENDING" -- quote --borrower "$ADMIN" --collateral 10000000
  echo "→ $RUN_OUT (tx $LAST_TX), SEP-40 lastprice: $view"
  SCENARIOS=$(jq -c --arg id "$1" --arg t "$2" --arg e "$3" --argjson s "$TXS" \
    --argjson q "$RUN_OUT" --arg qtx "$LAST_TX" --argjson v "$view" \
    '. + [{id: $id, title: $t, expect: $e, setup_txs: $s, quote: $q, quote_tx: $qtx, sep40_lastprice: $v}]' <<<"$SCENARIOS")
  TXS="[]"
}

log "Scenario 1: three healthy oracles"
NOW="$(date +%s)"
set_price s1_m1 "$M1" 100000 "$NOW"; set_price s1_m2 "$M2" 100020 "$NOW"; set_price s1_m3 "$M3" 99990 "$NOW"
scenario healthy "Three healthy oracles agree" approved

log "Scenario 2: attacker pumps one oracle 10x"
set_price s2_m3 "$M3" 1000000 "$(date +%s)"
scenario pump "One oracle pumped 10x: voted out, loan moves \$5" approved

log "Scenario 3: two oracles go stale (2h old)"
OLD=$(( $(date +%s) - 7200 ))
set_price s3_m2 "$M2" 100020 "$OLD"; set_price s3_m3 "$M3" 99990 "$OLD"
scenario stale "Two oracles stale: refused (code 2)" refused

log "Scenario 4: one oracle down, the other two disagree by 20%"
NOW="$(date +%s)"
clear_price s4_m3 "$M3"; set_price s4_m2 "$M2" 120000 "$NOW"; set_price s4_m1 "$M1" 100000 "$NOW"
scenario disagree "Outage + 20% disagreement: refused (code 3)" refused

log "Restoring healthy demo state"
NOW="$(date +%s)"
set_price r_m1 "$M1" 100000 "$NOW"; set_price r_m2 "$M2" 100020 "$NOW"; set_price r_m3 "$M3" 99990 "$NOW"
TXS="[]"

# ---------------------------------------------------------------- output
jq -n \
  --arg network "$NETWORK" --arg at "$(date -u +%FT%TZ)" --arg admin "$ADMIN" \
  --arg live_guard "$LIVE_GUARD" --arg live_guard_tx "$LIVE_GUARD_TX" \
  --arg live_demo "$LIVE_DEMO" --arg live_demo_tx "$LIVE_DEMO_TX" \
  --argjson live_report "$LIVE_REPORT" --argjson live_quote "$LIVE_QUOTE" --arg live_quote_tx "$LIVE_QUOTE_TX" \
  --arg live_oracle "$LIVE_ORACLE" --arg live_oracle_tx "$LIVE_ORACLE_TX" --arg live_oracle_map_tx "$LIVE_ORACLE_MAP_TX" \
  --arg guard_freeze_tx "$LIVE_GUARD_FREEZE_TX" --arg oracle_freeze_tx "$LIVE_ORACLE_FREEZE_TX" \
  --argjson live_lastprice "$LIVE_LASTPRICE" --arg demo_oracle "$DEMO_ORACLE" \
  --arg m1 "$M1" --arg m2 "$M2" --arg m3 "$M3" --arg demo_guard "$DEMO_GUARD" --arg demo_lending "$DEMO_LENDING" \
  --argjson scenarios "$SCENARIOS" \
  --arg reflector "$REFLECTOR_CEX" --arg redstone "$REDSTONE_BTC" --arg chainlink "$CHAINLINK_PROXY" --arg cl_id "$CHAINLINK_BTC_ID" '
{
  network: $network, deployed_at: $at, admin: $admin,
  oracles: { reflector_cex: $reflector, redstone_btc_feed: $redstone, chainlink_proxy: $chainlink, chainlink_btc_feed_id: $cl_id },
  live: { guard: $live_guard, guard_deploy_tx: $live_guard_tx, lending_demo: $live_demo, lending_demo_deploy_tx: $live_demo_tx,
          report_at_deploy: $live_report, quote_at_deploy: $live_quote, quote_tx: $live_quote_tx,
          guard_oracle: $live_oracle, guard_oracle_deploy_tx: $live_oracle_tx, guard_oracle_set_feed_tx: $live_oracle_map_tx,
          guard_freeze_tx: $guard_freeze_tx, guard_oracle_freeze_tx: $oracle_freeze_tx,
          sep40_lastprice_at_deploy: $live_lastprice },
  demo: { mock_oracles: [$m1, $m2, $m3], guard: $demo_guard, lending_demo: $demo_lending, guard_oracle: $demo_oracle,
          scenarios: $scenarios }
}' > "$OUT"

log "Checking every scenario matched its expected outcome"
# approved => quote has "Approved"; refused => quote has "Refused". Fail loudly otherwise.
BAD=$(jq -r '.demo.scenarios[]
  | select((.expect == "approved" and ((.quote | has("Approved") | not) or .sep40_lastprice == null))
        or (.expect == "refused"  and ((.quote | has("Refused")  | not) or .sep40_lastprice != null)))
  | .id' "$OUT" | tr '\n' ' ')
if [ -n "$BAD" ]; then
  echo "✖ Unexpected outcome in scenario(s): $BAD" >&2
  exit 1
fi
MISSING=$(jq -r '[.live.guard_deploy_tx, .live.quote_tx, (.demo.scenarios[].quote_tx)] | map(select(. == "")) | length' "$OUT")
if [ "$MISSING" != "0" ]; then
  echo "⚠ $MISSING transaction hash(es) could not be read from CLI output; see $LOG_DIR" >&2
fi

log "Done → $OUT"
cat "$OUT"
