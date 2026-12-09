import { createPublicClient, http, type Address, type Hex } from "viem";
import { simulateContract } from "viem/actions";

const client = createPublicClient({ transport: http(process.env.RPC_URL) });
const settings = { stateOverride: [], blockOverrides: {} };

export async function check(to: Address, data: Hex, abi: readonly unknown[]) {
  const options = { to, data, stateOverride: settings.stateOverride };
  await client.call({ to, data });
  await simulateContract(client, { address: to, abi, functionName: "f" });
  await client.estimateGas({ account: to, to });
  await client.readContract({ address: to, abi, functionName: "f" });
  await client.estimateGas({ account: to, to, blockOverrides: { number: 1n } });
  await client.call(options);
  await client.getBalance({ address: to, stateOverride: [] } as never);
  configure({ stateOverride: [], blockOverrides: {} });
  await client.call({ to, data, stateOverride: undefined });
  return settings;
}

declare function configure(o: object): void;
