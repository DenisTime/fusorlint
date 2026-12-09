import { createPublicClient, http, parseAbi } from "viem";
import { multicall } from "viem/actions";
import * as viem from "viem/actions";

const abi = parseAbi(["function balanceOf(address) view returns (uint256)"]);
const url = process.env.RPC_URL!;

export const client = createPublicClient({
  transport: http(url),
  batch: { multicall: true }, // flagged
});

export const waiting = createPublicClient({
  transport: http(url),
  batch: { multicall: { wait: 16 } }, // flagged
});

export const balances = await client.multicall({ // flagged
  contracts: [{ address: "0x0", abi, functionName: "balanceOf", args: ["0x0"] }],
});

export const throughAction = await multicall(client, { contracts: [] }); // flagged

export const throughNamespace = await viem.multicall(client, { contracts: [] }); // flagged

export const notDeployless = await client.multicall({ contracts: [], deployless: false }); // flagged
export const unsure = await client.multicall({ contracts: [], deployless: flag }); // flagged
