import AttackBench from "@/components/AttackBench";
import BreakerBench from "@/components/BreakerBench";
import CodeBlock from "@/components/CodeBlock";
import LiveBoard from "@/components/LiveBoard";
import {
  EXPLORER,
  HACKATHON_URL,
  INCIDENT_URL,
  REFUSAL_REASONS,
  REPO_URL,
  type Scenario,
  deployment,
  replayTx,
  short,
  usd,
} from "@/lib/guard";

const INTEGRATION = `// In your contract: ask the guard, never one oracle.
let guard = GuardClient::new(&env, &guard_id);

match guard.try_get_price() {
    Ok(Ok(p)) => lend_against(p.price, p.decimals),
    // 2 = not enough fresh oracles, 3 = they disagree
    Err(Ok(reason)) => panic_with_error!(&env, reason),
    _ => panic_with_error!(&env, Error::GuardDown),
}`;

function outcome(s: Scenario): { text: string; refused: boolean } {
  if (s.quote.Approved) {
    return { text: `Lend ${usd(s.quote.Approved.max_borrow, 7, 0)}`, refused: false };
  }
  const code = Number(s.quote.Refused ?? 0);
  return { text: `Refused, ${REFUSAL_REASONS[code] ?? `code ${code}`}`, refused: true };
}

function TxLink({ tx, children }: { tx?: string; children: string }) {
  return tx ? <a href={`${EXPLORER}/tx/${tx}`}>{children}</a> : <>{children}</>;
}

const PLANNED: Pick<Scenario, "id" | "title">[] = [
  { id: "healthy", title: "Three healthy oracles agree" },
  { id: "pump", title: "One oracle pumped 10x" },
  { id: "stale", title: "Two oracles two hours old" },
  { id: "disagree", title: "One down, two 20% apart" },
];

export default function Home() {
  const d = deployment;
  const scenarios = d?.demo.scenarios ?? [];

  return (
    <>
      <a className="skip" href="#main">
        Skip to content
      </a>

      <header className="mast">
        <div className="container mast__row">
          <a href="#main" className="mast__word">
            Price Guard
          </a>
          <nav aria-label="Primary" className="mast__nav">
            <a href="#runs">Attack runs</a>
            <a href={REPO_URL}>Source</a>
          </nav>
        </div>
      </header>

      <main id="main">
        {/* ---------------------------------------------------------------- hero */}
        <section className="hero container" aria-labelledby="hero-title">
          <div className="hero__text">
            <h1 id="hero-title">Stop a Blend pool lending on a bad price.</h1>
            <p className="lead">
              A live pool can never change its oracle. It can change its admin. Give that role to Pool Breaker, and
              anyone can pause borrowing when independent oracles disagree with the pool.
            </p>
            <div className="actions">
              <a className="btn btn--primary" href={`${REPO_URL}/blob/main/docs/ADOPT.md`}>
                Guard your pool
              </a>
              <a className="btn" href={`${REPO_URL}/blob/main/contracts/pool-breaker/src/lib.rs`}>
                Read the contract
              </a>
            </div>
          </div>
          <BreakerBench />
        </section>

        {/* ---------------------------------------------------------------- blend */}
        <section className="blend container" aria-labelledby="blend-title">
          <div className="blend__text">
            <h2 id="blend-title">One bad price cost $10M.</h2>
            <p className="lead">
              In February a manipulated price <a href={INCIDENT_URL}>drained a Blend pool</a> on Stellar. We replayed
              its loans on testnet, on real Blend v2 pool contracts. A pool that already exists can use Pool Breaker. A
              new one can use Guard Oracle, which never passes on a price that oracles disagree about.
            </p>
            <div className="actions">
              <a className="btn" href={`${REPO_URL}/blob/main/docs/YIELDBLOX.md`}>
                Read the replay
              </a>
            </div>
          </div>
          <table className="versus">
            <thead>
              <tr>
                <th scope="col">USTRY reported at $106.74, not $1.06</th>
                <th scope="col">One oracle</th>
                <th scope="col">Guard Oracle</th>
                <th scope="col">One oracle, breaker tripped</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <th scope="row">Borrow 1,000,196 USDC</th>
                <td data-bad="true">
                  <TxLink tx={replayTx("single-oracle", "borrow_1")}>Lent</TxLink>
                </td>
                <td>
                  <TxLink tx={replayTx("guarded", "borrow_1")}>Refused</TxLink>
                </td>
                <td>
                  <TxLink tx={replayTx("breaker", "borrow_1")}>Refused</TxLink>
                </td>
              </tr>
              <tr>
                <th scope="row">Borrow 61,249,278 XLM</th>
                <td data-bad="true">
                  <TxLink tx={replayTx("single-oracle", "borrow_2")}>Lent</TxLink>
                </td>
                <td>
                  <TxLink tx={replayTx("guarded", "borrow_2")}>Refused</TxLink>
                </td>
                <td>
                  <TxLink tx={replayTx("breaker", "borrow_2")}>Refused</TxLink>
                </td>
              </tr>
              <tr>
                <th scope="row">Lost by the pool</th>
                <td data-bad="true">$10.86M</td>
                <td>$0</td>
                <td>$0</td>
              </tr>
            </tbody>
          </table>
        </section>

        {/* ---------------------------------------------------------------- live guard */}
        <section id="live" className="live container" aria-labelledby="live-title">
          <div className="live__text">
            <h2 id="live-title">Who decides the price is bad?</h2>
            <p className="lead">
              Price Guard. It asks Reflector, RedStone and Chainlink, and answers only when they agree. This one is
              running on testnet now.
            </p>
          </div>
          <LiveBoard guard={d?.live.guard ?? null} reader={d?.admin ?? null} snapshot={d?.live.report_at_deploy ?? null} />
        </section>

        {/* ---------------------------------------------------------------- try an attack */}
        <section id="try" className="try container" aria-labelledby="try-title">
          <div className="try__text">
            <h2 id="try-title">Try to fool the guard.</h2>
            <p className="lead">Attack any oracle and watch two lenders decide on a loan against 1 BTC.</p>
          </div>
          <AttackBench />
        </section>

        {/* ---------------------------------------------------------------- workflow */}
        <section className="flow container" aria-labelledby="flow-title">
          <h2 id="flow-title">Four checks before a price leaves.</h2>
          <ol className="stages">
            <li className="stage">
              <h3>1. Read every oracle.</h3>
              <p>Each family speaks its own format. The guard converts all of them to one scale.</p>
              <table className="spec">
                <thead>
                  <tr>
                    <th scope="col">Oracle</th>
                    <th scope="col">Call</th>
                    <th scope="col">Arrives as</th>
                  </tr>
                </thead>
                <tbody>
                  <tr>
                    <th scope="row">Reflector</th>
                    <td>
                      <code>lastprice(asset)</code>
                    </td>
                    <td>SEP-40, seconds</td>
                  </tr>
                  <tr>
                    <th scope="row">RedStone</th>
                    <td>
                      <code>read_price_and_timestamp()</code>
                    </td>
                    <td>U256, milliseconds</td>
                  </tr>
                  <tr>
                    <th scope="row">Chainlink</th>
                    <td>
                      <code>latest_round(feed, 18)</code>
                    </td>
                    <td>I256, 18 decimals</td>
                  </tr>
                </tbody>
              </table>
            </li>

            <li className="stage">
              <h3>2. Drop what is stale.</h3>
              <p>Old, future-dated or unreadable answers never count.</p>
              <div className="sign">
                <span className="sign__figure num">10 min</span>
                <span className="sign__note">oldest price the demo guard accepts</span>
              </div>
            </li>

            <li className="stage">
              <h3>3. Vote out the outlier.</h3>
              <p>Take the median. Drop anything over 2% away.</p>
              <table className="vote">
                <tbody>
                  <tr>
                    <th scope="row">Oracle A</th>
                    <td className="num">$100,000</td>
                    <td>Used</td>
                  </tr>
                  <tr>
                    <th scope="row">Oracle B</th>
                    <td className="num">$100,020</td>
                    <td>Used</td>
                  </tr>
                  <tr data-state="outlier">
                    <th scope="row">Oracle C</th>
                    <td className="num">$1,000,000</td>
                    <td>
                      <span className="state">Outlier</span>
                    </td>
                  </tr>
                </tbody>
              </table>
            </li>

            <li className="stage">
              <h3>4. Answer, or refuse.</h3>
              <p>Below the quorum the guard returns an error, never a guess.</p>
              <CodeBlock code={INTEGRATION} label="Rust, in your contract" />
            </li>
          </ol>
        </section>

        {/* ---------------------------------------------------------------- attack runs */}
        <section id="runs" className="band band--ink" aria-labelledby="runs-title">
          <div className="container">
            <h2 id="runs-title">One control, three attacks.</h2>
            <p className="band__lead">
              A lending demo asks the guard how much it may lend against 1 BTC at 50% loan to value.
            </p>
            <table className="departures">
              <thead>
                <tr>
                  <th scope="col">Run</th>
                  <th scope="col">Outcome</th>
                  <th scope="col">Transaction</th>
                </tr>
              </thead>
              <tbody>
                {(scenarios.length ? scenarios : PLANNED).map((s) => {
                  const done = "quote" in s ? outcome(s as Scenario) : null;
                  const tx = "quote_tx" in s ? (s as Scenario).quote_tx : "";
                  return (
                    <tr key={s.id} data-refused={done?.refused ?? false}>
                      <th scope="row">{s.title}</th>
                      <td className="departures__figure">{done ? done.text : "Not run yet"}</td>
                      <td>{tx ? <a href={`${EXPLORER}/tx/${tx}`}>{short(tx, 8)}</a> : "none"}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            <p className="band__note">
              {d
                ? `Deployed ${d.deployed_at.slice(0, 10)} by the repository's deploy workflow. Every row links to its transaction.`
                : "Nothing deployed yet: these rows fill in when the testnet deploy workflow runs."}
            </p>
          </div>
        </section>

        {/* ---------------------------------------------------------------- truth table */}
        <section className="truth container" aria-labelledby="truth-title">
          <h2 id="truth-title">What is real, what is staged.</h2>
          <ul className="truth__grid">
            <li className="truth__cell" data-kind="real">
              <h3>Live guard</h3>
              <p>Real Reflector, RedStone and Chainlink feeds on testnet.</p>
            </li>
            <li className="truth__cell">
              <h3>Attack runs</h3>
              <p>Mock oracles, because we do not control the real ones. The two panels you can play with run in your browser.</p>
            </li>
            <li className="truth__cell">
              <h3>Blend result</h3>
              <p>Unmodified Blend v2 pool contracts on testnet. Test tokens, mock oracles, our own pools.</p>
            </li>
            <li className="truth__cell">
              <h3>Mainnet</h3>
              <p>Not deployed.</p>
            </li>
          </ul>
        </section>
      </main>

      <footer className="foot">
        <div className="container foot__grid">
          <p className="foot__word">Price Guard</p>
          <ul className="foot__links">
            <li>
              <a href={REPO_URL}>Source on GitHub</a>
            </li>
            <li>
              <a href={HACKATHON_URL}>Stellar Hacks: Full Orbit</a>
            </li>
            {d ? (
              <li>
                <a href={`${EXPLORER}/contract/${d.live.guard}`}>Live guard on stellar.expert</a>
              </li>
            ) : null}
          </ul>
          <p className="foot__note">Built by Plutoski for Stellar Hacks. MIT licence.</p>
        </div>
      </footer>
    </>
  );
}
