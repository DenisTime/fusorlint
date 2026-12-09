import { createPublicClient, http } from "viem";

// Përshëndetje 🚀: a client for the rollup.
export const client = createPublicClient({
  transport: http("https://gateway.example/rpc/fk_canary0000000000.AbCdEfGh12345678"),
  batch: { multicall: true },
});

// fusorlint-disable-next-line ts/unlisted-action
export const quiet = await client.getLogs();
export const logs = await client.getLogs();
