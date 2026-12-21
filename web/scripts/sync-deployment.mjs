// Copies the deployment files written by the testnet workflows (../deployments) into web/data
// so the site can import them. If one does not exist yet, its committed placeholder stays and
// the site shows no transaction links instead of invented data.
import { copyFileSync, existsSync } from "node:fs";
import { fileURLToPath } from "node:url";

for (const name of ["testnet.json", "yieldblox-replay.json"]) {
  const src = fileURLToPath(new URL(`../../deployments/${name}`, import.meta.url));
  const dest = fileURLToPath(new URL(`../data/${name}`, import.meta.url));
  if (existsSync(src)) {
    copyFileSync(src, dest);
    console.log(`sync-deployment: using deployments/${name}`);
  } else {
    console.log(`sync-deployment: no ${name} yet, keeping placeholder`);
  }
}
