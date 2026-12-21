// Copies ../deployments/testnet.json (written by the "Deploy to testnet" workflow)
// into web/data so the site can import it. If it does not exist yet, the committed
// placeholder stays and the site shows "not deployed yet" instead of invented data.
import { copyFileSync, existsSync } from "node:fs";
import { fileURLToPath } from "node:url";

const src = fileURLToPath(new URL("../../deployments/testnet.json", import.meta.url));
const dest = fileURLToPath(new URL("../data/testnet.json", import.meta.url));

if (existsSync(src)) {
  copyFileSync(src, dest);
  console.log("sync-deployment: using deployments/testnet.json");
} else {
  console.log("sync-deployment: no deployment yet, keeping placeholder");
}
