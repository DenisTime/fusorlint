// A project of its own with functions that share names with viem and ethers.
import { getLogs, multicall } from "./logs";
import { client, contract, provider } from "./backend";

export async function load(address: string) {
  const logs = await client.getLogs({ address });
  const same = await getLogs(client, { address });
  client.watchEvent({ address, onLogs: () => {} });
  await provider.getLogs({ address });
  await contract.queryFilter("Transfer");
  contract.on("Transfer", () => {});
  await client.request({ method: "eth_getLogs", params: [] });
  await provider.send("eth_newFilter", []);
  await client.call({ to: address, stateOverride: [] });
  await multicall([]);
  return [logs, same];
}
