#!/usr/bin/env bash
# Replay the YieldBlox hack on Stellar testnet against real Blend v2 pools.
#
# Deploys Blend's own unmodified contracts (contracts/guard-oracle/tests/fixtures/blend),
# creates three identical pools and sends the hack's loans to each:
#   single-oracle  trusts the oracle that gets manipulated
#   guarded        trusts Guard Oracle
#   breaker        trusts the manipulated oracle too, but its admin is a Pool Breaker
# docs/YIELDBLOX.md explains where the numbers come from.
#
# Needs: stellar CLI (v23+), built WASM in target/wasm32v1-none/release/, jq.
# Output: deployments/yieldblox-replay.json
#
# Usage:  ./scripts/replay-yieldblox.sh
set -euo pipefail

NETWORK="${STELLAR_NETWORK_NAME:-testnet}"
KEY="${DEPLOYER_KEY_NAME:-price-guard-replay}"
WASM_DIR="target/wasm32v1-none/release"
BLEND_DIR="contracts/guard-oracle/tests/fixtures/blend"
OUT="deployments/yieldblox-replay.json"
LOG_DIR="deployments/logs"
mkdir -p "$(dirname "$OUT")" "$LOG_DIR"

# shellcheck source=scripts/lib.sh
source "$(dirname "$0")/lib.sh"

# --- On-chain values from 22 February 2026, 7 decimals (same constants as tests/blend.rs)
USTRY_SUPPLY_1=130032374199
USDC_BORROW_1=10001967040837
USTRY_SUPPLY_2=1400000000000
XLM_BORROW_2=612492783064502
USTRY_HONEST=10574237
USTRY_MANIPULATED=1067372830
XLM_PRICE=1609348
# --- Ours: liquidity per pool, and one 0.90 risk factor for every asset
BREAKER_COOLDOWN=60 # short, so the script can show the reset
USDC_LIQUIDITY=15000000000000
XLM_LIQUIDITY=1100000000000000
ONE=10000000

unquote() { tr -d '"' <<<"$RUN_OUT"; }

(cd "$BLEND_DIR" && sha256sum --check --quiet SHA256SUMS) # refuse to run on altered Blend code
fund_account

# ---------------------------------------------------------------- tokens
# Test tokens issued by the throwaway account, which therefore has an unlimited supply.
log "Issuing test tokens"
asset() { # asset <code>   -> ASSET
  run "asset_$1" stellar contract asset deploy --asset "$1:$ADMIN" --source "$KEY" --network "$NETWORK"
  ASSET="$(tail -1 <<<"$RUN_OUT")"
  echo "$1: $ASSET"
}
asset TBLND; BLND="$ASSET"
asset TUSDC; USDC="$ASSET"
asset TXLM; XLM="$ASSET"
asset TUSTRY; USTRY="$ASSET"

# ---------------------------------------------------------------- Blend protocol
log "Deploying Blend v2 (unmodified contracts)"
run pool_upload stellar contract upload --wasm "$BLEND_DIR/pool.wasm" --source "$KEY" --network "$NETWORK"
POOL_HASH="$(tail -1 <<<"$RUN_OUT")"
echo "pool code hash: $POOL_HASH"

deploy comet "$BLEND_DIR/comet.wasm"; COMET="$DEPLOYED"
invoke comet_init "$COMET" -- init --controller "$ADMIN" --tokens "[\"$BLND\",\"$USDC\"]" \
  --weights '["8000000","2000000"]' --balances '["10000000000","250000000"]' --swap_fee 30000
invoke comet_join "$COMET" -- join_pool --pool_amount_out 1999000000000 \
  --max_amounts_in '["20000000000000","500000000000"]' --user "$ADMIN"

deploy emitter "$BLEND_DIR/emitter.wasm"; EMITTER="$DEPLOYED"
# Backstop and factory each need the other's address, so fix both addresses in advance.
SALT_BACKSTOP="$(printf '%064x' 1)"
SALT_FACTORY="$(printf '%064x' 2)"
id_for() { stellar contract id wasm --salt "$1" --source-account "$KEY" --network "$NETWORK" 2>/dev/null; }
BACKSTOP="$(id_for "$SALT_BACKSTOP")"
FACTORY="$(id_for "$SALT_FACTORY")"
invoke emitter_init "$EMITTER" -- initialize --blnd_token "$BLND" --backstop "$BACKSTOP" --backstop_token "$COMET"
deploy backstop "$BLEND_DIR/backstop.wasm" --salt "$SALT_BACKSTOP" -- --backstop_token "$COMET" \
  --emitter "$EMITTER" --blnd_token "$BLND" --usdc_token "$USDC" --pool_factory "$FACTORY" --drop_list '[]'
[ "$DEPLOYED" = "$BACKSTOP" ] || { echo "✖ backstop address mismatch" >&2; exit 1; }
deploy factory "$BLEND_DIR/pool_factory.wasm" --salt "$SALT_FACTORY" -- --pool_init_meta \
  "$(jq -nc --arg b "$BACKSTOP" --arg l "$BLND" --arg h "$POOL_HASH" '{backstop: $b, blnd_id: $l, pool_hash: $h}')"
[ "$DEPLOYED" = "$FACTORY" ] || { echo "✖ factory address mismatch" >&2; exit 1; }

# ---------------------------------------------------------------- oracles
log "Deploying three mock oracles and Guard Oracle over them"
stellar_asset() { jq -nc --arg a "$1" '{Stellar: $a}'; }
set_price() { # set_price <log> <oracle> <token> <price>
  invoke "$1" "$2" -- set_price --asset "$(stellar_asset "$3")" --price "$4" --timestamp "$(date +%s)"
}
MOCKS=()
for i in 1 2 3; do
  deploy "replay_mock$i" "$WASM_DIR/mock_oracle.wasm" -- --admin "$ADMIN" --decimals 7
  MOCKS+=("$DEPLOYED")
done
MANIPULATED="${MOCKS[2]}" # the naive pool trusts this one alone

deploy replay_oracle "$WASM_DIR/guard_oracle.wasm" -- --admin "$ADMIN" --decimals 7 --base '{"Other":"USD"}'
GUARD_ORACLE="$DEPLOYED"
GUARDS="{}"
for pair in "USDC:$USDC" "XLM:$XLM" "USTRY:$USTRY"; do
  code="${pair%%:*}"; token="${pair##*:}"
  config=$(jq -nc --arg t "$token" --args '
    { sources: [ $ARGS.positional[] | {source: {Sep40: [., {Stellar: $t}]}, max_age: 3600} ],
      max_future_drift: 120, max_deviation_bps: 200, min_sources: 2, decimals: 7 }' "${MOCKS[@]}")
  deploy "guard_$code" "$WASM_DIR/price_guard.wasm" -- --admin "$ADMIN" --config "$config"
  GUARDS=$(jq -c --arg k "$code" --arg v "$DEPLOYED" '. + {($k): $v}' <<<"$GUARDS")
  invoke "feed_$code" "$GUARD_ORACLE" -- set_feed --asset "$(stellar_asset "$token")" --guard "$DEPLOYED"
done

log "Honest prices on all three oracles"
for i in 0 1 2; do
  set_price "honest_usdc_$i" "${MOCKS[$i]}" "$USDC" "$ONE"
  set_price "honest_xlm_$i" "${MOCKS[$i]}" "$XLM" "$XLM_PRICE"
  set_price "honest_ustry_$i" "${MOCKS[$i]}" "$USTRY" "$USTRY_HONEST"
done

# ---------------------------------------------------------------- pools
RESERVE='{"decimals":7,"c_factor":9000000,"l_factor":9000000,"util":7500000,"max_util":9500000,
  "r_base":100000,"r_one":500000,"r_two":5000000,"r_three":15000000,"reactivity":20,"index":0,
  "supply_cap":"10000000000000000","enabled":true}'
new_pool() { # new_pool <name> <oracle> <salt>   -> POOL, POOL_TX
  log "Creating the $1 pool"
  invoke "pool_$1" "$FACTORY" -- deploy --admin "$ADMIN" --name "$1" --salt "$(printf '%064x' "$3")" \
    --oracle "$2" --backstop_take_rate 1000000 --max_positions 4 --min_collateral "$ONE"
  POOL="$(unquote)"; POOL_TX="$LAST_TX"
  echo "$POOL (tx $POOL_TX)"
  local token
  for token in "$USDC" "$XLM" "$USTRY"; do
    invoke "pool_$1_queue" "$POOL" -- queue_set_reserve --asset "$token" --metadata "$RESERVE"
    invoke "pool_$1_set" "$POOL" -- set_reserve --asset "$token"
  done
  invoke "pool_$1_backstop" "$BACKSTOP" -- deposit --from "$ADMIN" --pool_address "$POOL" --amount 500000000000
  invoke "pool_$1_status" "$POOL" -- set_status --pool_status 3
  invoke "pool_$1_activate" "$POOL" -- update_status
  # Lenders' money: request type 0 is a plain supply.
  invoke "pool_$1_lend" "$POOL" -- submit --from "$ADMIN" --spender "$ADMIN" --to "$ADMIN" --requests \
    "$(jq -nc --arg u "$USDC" --arg x "$XLM" --arg ua "$USDC_LIQUIDITY" --arg xa "$XLM_LIQUIDITY" '
      [ {address: $u, amount: $ua, request_type: 0}, {address: $x, amount: $xa, request_type: 0} ]')"
}
new_pool single-oracle "$MANIPULATED" 11; NAIVE_POOL="$POOL"; NAIVE_POOL_TX="$POOL_TX"
new_pool guarded "$GUARD_ORACLE" 12; GUARDED_POOL="$POOL"; GUARDED_POOL_TX="$POOL_TX"

new_pool breaker "$MANIPULATED" 13; BREAKER_POOL="$POOL"; BREAKER_POOL_TX="$POOL_TX"

log "Handing the breaker pool's admin role to a Pool Breaker"
deploy pool_breaker "$WASM_DIR/pool_breaker.wasm" -- --config "$(jq -nc --arg o "$ADMIN" --arg p "$BREAKER_POOL" \
  --arg u "$USTRY" --arg x "$XLM" --arg c "$USDC" --argjson g "$GUARDS" --argjson cd "$BREAKER_COOLDOWN" '
  { owner: $o, pool: $p, guards: {($c): $g.USDC, ($x): $g.XLM, ($u): $g.USTRY}, max_deviation_bps: 500, cooldown: $cd }')"
BREAKER="$DEPLOYED"
invoke breaker_propose "$BREAKER_POOL" -- propose_admin --new_admin "$BREAKER"
invoke breaker_accept "$BREAKER" -- accept_admin; HANDOVER_TX="$LAST_TX"

# ---------------------------------------------------------------- the attack
log "Deploying the attacker and giving it the USTRY used in the hack, once per pool"
deploy attacker "$WASM_DIR/replay_attacker.wasm" -- --admin "$ADMIN"; ATTACKER="$DEPLOYED"
invoke attacker_funds "$USTRY" -- transfer --from "$ADMIN" --to "$ATTACKER" \
  --amount "$((3 * (USTRY_SUPPLY_1 + USTRY_SUPPLY_2)))"

STEPS="[]"
record() { # record <pool> <step> <outcome-json>
  echo "$1 / $2: $3 (tx $LAST_TX)"
  STEPS=$(jq -c --arg p "$1" --arg s "$2" --argjson o "$3" --arg t "$LAST_TX" \
    '. + [{pool: $p, step: $s, outcome: $o, tx: $t}]' <<<"$STEPS")
}
supply() { # supply <pool-name> <pool-id> <step> <amount>
  invoke "$1_$3" "$ATTACKER" -- supply --pool "$2" --asset "$USTRY" --amount "$4"
  record "$1" "$3" '"Supplied"'
}
borrow() { # borrow <pool-name> <pool-id> <step> <asset> <amount>
  invoke "$1_$3" "$ATTACKER" -- borrow --pool "$2" --asset "$4" --amount "$5"
  record "$1" "$3" "$RUN_OUT"
}

supply breaker "$BREAKER_POOL" supply_1 "$USTRY_SUPPLY_1"
log "Control: at honest prices both pools refuse the first loan"
supply single-oracle "$NAIVE_POOL" supply_1 "$USTRY_SUPPLY_1"
supply guarded "$GUARDED_POOL" supply_1 "$USTRY_SUPPLY_1"
borrow single-oracle "$NAIVE_POOL" control "$USDC" "$USDC_BORROW_1"
borrow guarded "$GUARDED_POOL" control "$USDC" "$USDC_BORROW_1"

log "One oracle now reports USTRY at \$106.7372830 instead of \$1.0574237"
set_price manipulate "$MANIPULATED" "$USTRY" "$USTRY_MANIPULATED"; MANIPULATE_TX="$LAST_TX"
echo "tx $MANIPULATE_TX"

for target in "single-oracle:$NAIVE_POOL" "guarded:$GUARDED_POOL"; do
  name="${target%%:*}"; pool="${target##*:}"
  log "Replaying the hack on the $name pool"
  borrow "$name" "$pool" borrow_1 "$USDC" "$USDC_BORROW_1"
  supply "$name" "$pool" supply_2 "$USTRY_SUPPLY_2"
  borrow "$name" "$pool" borrow_2 "$XLM" "$XLM_BORROW_2"
done
log "The guarded pool still lends what the real collateral supports"
borrow guarded "$GUARDED_POOL" honest_loan "$USDC" "$((100000 * ONE))"

log "Breaker pool: a second account with no role in the pool pulls the breaker, then the attack arrives"
BYSTANDER="$KEY-bystander"
stellar keys generate "$BYSTANDER" --network "$NETWORK" --fund --overwrite >/dev/null 2>&1 || \
  stellar keys fund "$BYSTANDER" --network "$NETWORK"
KEY="$BYSTANDER" invoke breaker_trip "$BREAKER" -- trip --asset "$USTRY"
TRIPPED_AT="$(date +%s)"
record breaker trip "$RUN_OUT"
borrow breaker "$BREAKER_POOL" borrow_1 "$USDC" "$USDC_BORROW_1"
supply breaker "$BREAKER_POOL" supply_2 "$USTRY_SUPPLY_2"
borrow breaker "$BREAKER_POOL" borrow_2 "$XLM" "$XLM_BORROW_2"

log "The price recovers, the cooldown passes, and the same bystander reopens the pool"
set_price recover "$MANIPULATED" "$USTRY" "$USTRY_HONEST"; RECOVER_TX="$LAST_TX"
while [ "$(date +%s)" -lt $((TRIPPED_AT + BREAKER_COOLDOWN + 15)) ]; do sleep 5; done
KEY="$BYSTANDER" invoke breaker_reset "$BREAKER" -- reset
record breaker reset "$RUN_OUT"
borrow breaker "$BREAKER_POOL" honest_loan "$USDC" "$((100000 * ONE))"

invoke left_usdc_breaker "$USDC" -- balance --id "$BREAKER_POOL"; BREAKER_USDC="$(unquote)"
invoke left_xlm_breaker "$XLM" -- balance --id "$BREAKER_POOL"; BREAKER_XLM="$(unquote)"
invoke left_usdc_naive "$USDC" -- balance --id "$NAIVE_POOL"; NAIVE_USDC="$(unquote)"
invoke left_xlm_naive "$XLM" -- balance --id "$NAIVE_POOL"; NAIVE_XLM="$(unquote)"
invoke left_usdc_guarded "$USDC" -- balance --id "$GUARDED_POOL"; GUARDED_USDC="$(unquote)"
invoke left_xlm_guarded "$XLM" -- balance --id "$GUARDED_POOL"; GUARDED_XLM="$(unquote)"

# ---------------------------------------------------------------- output
jq -n --arg network "$NETWORK" --arg at "$(date -u +%FT%TZ)" --arg admin "$ADMIN" \
  --arg hash "$POOL_HASH" --arg factory "$FACTORY" --arg backstop "$BACKSTOP" \
  --arg usdc "$USDC" --arg xlm "$XLM" --arg ustry "$USTRY" --arg blnd "$BLND" \
  --arg guard_oracle "$GUARD_ORACLE" --argjson guards "$GUARDS" --arg attacker "$ATTACKER" \
  --arg np "$NAIVE_POOL" --arg nt "$NAIVE_POOL_TX" --arg gp "$GUARDED_POOL" --arg gt "$GUARDED_POOL_TX" \
  --arg nu "$NAIVE_USDC" --arg nx "$NAIVE_XLM" --arg gu "$GUARDED_USDC" --arg gx "$GUARDED_XLM" \
  --arg bp "$BREAKER_POOL" --arg bt "$BREAKER_POOL_TX" --arg bu "$BREAKER_USDC" --arg bx "$BREAKER_XLM" \
  --arg breaker "$BREAKER" --arg bystander "$(stellar keys address "$BYSTANDER")" --arg handover "$HANDOVER_TX" --arg recover "$RECOVER_TX" \
  --arg usdc0 "$USDC_LIQUIDITY" --arg xlm0 "$XLM_LIQUIDITY" \
  --arg manipulate "$MANIPULATE_TX" --argjson steps "$STEPS" --args '
{
  network: $network, deployed_at: $at, admin: $admin,
  blend: { pool_wasm_hash: $hash, pool_factory: $factory, backstop: $backstop },
  tokens: { TUSDC: $usdc, TXLM: $xlm, TUSTRY: $ustry, TBLND: $blnd },
  oracles: { mocks: $ARGS.positional, manipulated: $ARGS.positional[2], guard_oracle: $guard_oracle, guards: $guards },
  attacker: $attacker, manipulate_tx: $manipulate, recover_tx: $recover,
  breaker: { id: $breaker, admin_handover_tx: $handover, tripped_and_reset_by: $bystander },
  liquidity_before: { usdc: $usdc0, xlm: $xlm0 },
  pools: {
    "single-oracle": { id: $np, create_tx: $nt, usdc_after: $nu, xlm_after: $nx },
    guarded: { id: $gp, create_tx: $gt, usdc_after: $gu, xlm_after: $gx },
    breaker: { id: $bp, create_tx: $bt, usdc_after: $bu, xlm_after: $bx }
  },
  steps: $steps
}' "${MOCKS[@]}" > "$OUT"

log "Checking every step matched its expected outcome"
# Blend errors: 1205 InvalidHf, the collateral does not support the loan; 1206 InvalidPoolStatus,
# borrowing is paused. `reset` returns pool status 1, active.
EXPECTED='{"single-oracle":{"supply_1":"Supplied","control":{"Refused":1205},"borrow_1":"Lent","supply_2":"Supplied","borrow_2":"Lent"},
  "guarded":{"supply_1":"Supplied","control":{"Refused":1205},"borrow_1":{"Refused":1205},"supply_2":"Supplied","borrow_2":{"Refused":1205},"honest_loan":"Lent"},
  "breaker":{"supply_1":"Supplied","trip":{"Deviates":999408},"borrow_1":{"Refused":1206},"supply_2":"Supplied","borrow_2":{"Refused":1206},"reset":1,"honest_loan":"Lent"}}'
ACTUAL=$(jq -c 'reduce .steps[] as $s ({}; .[$s.pool][$s.step] = $s.outcome)' "$OUT")
if ! jq -e --argjson a "$ACTUAL" '. == $a' <<<"$EXPECTED" >/dev/null; then
  echo "✖ Unexpected outcome. Got: $ACTUAL" >&2
  exit 1
fi
if ! jq -e '[.manipulate_tx, .recover_tx, .steps[].tx] | all(length == 64)' "$OUT" >/dev/null; then
  echo "⚠ some transaction hashes could not be read from CLI output; see $LOG_DIR" >&2
fi

log "Done → $OUT"
cat "$OUT"
