// Calls named call, readContract or simulateContract that are not viem's.
import { createPublicClient, http } from "viem";
import { openDb } from "./db";

export const client = createPublicClient({ transport: http(process.env.RPC_URL) });
const db = openDb();

function readContract(target: unknown, options: object) {
  return [target, options];
}

export function run(fn: (o: object) => void, thisArg: object) {
  fn.call(thisArg, { stateOverride: [1] });
  db.call({ stateOverride: [] });
  readContract(client, { stateOverride: [] });
  client.simulateContract(client, { blockOverrides: {} });
}
