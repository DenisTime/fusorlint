import { createPublicClient, http, type Address, type Hex } from "viem";
import { simulateContract } from "viem/actions";

const client = createPublicClient({ transport: http(process.env.RPC_URL) });

export async function check(to: Address, data: Hex, abi: readonly unknown[]) {
  const stateOverride = [{ address: to, balance: 1n }];
  await client.call({ to, data, stateOverride: [{ address: to, balance: 1n }] });
  await simulateContract(client, { address: to, abi, functionName: "f", blockOverrides: { number: 1n } });
  await client.estimateGas({ account: to, to, stateOverride });
  await client.readContract({ address: to, abi, functionName: "f", stateOverride });
  await client.call({ to, data, blockOverrides: { time: 1n } });
  await client.simulateContract({ address: to, abi, functionName: "f", stateOverride });
}
