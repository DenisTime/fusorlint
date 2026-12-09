import { createPublicClient, http, type Address, type PublicClient } from "viem";
import { getLogs, watchContractEvent as watchEvents } from "viem/actions";
import * as actions from "viem/actions";

const client = createPublicClient({ transport: http(process.env.RPC_URL) });
const publicClient = client;

export async function read(address: Address, abi: unknown[]) {
  const logs = await client.getLogs({ address });
  const same = await getLogs(client, { address });
  publicClient.watchEvent({ address, onLogs: () => {} });
  const filter = await client.createEventFilter();
  await client.createAccessList({ to: address });
  watchEvents(client, { address, abi, onLogs: () => {} });
  await actions.getFilterChanges(client, { filter });
  return [logs, same];
}

export async function given(received, typed: PublicClient) {
  await received.getLogs();
  return typed.getLogs();
}

const hardhatClient = await hre.viem.getPublicClient();
await hardhatClient.getLogs();

const { watchEvent } = await import("viem/actions");
watchEvent(client, { onLogs: () => {} });

import viemActions = require("viem/actions");
viemActions.createBlockFilter(client);
