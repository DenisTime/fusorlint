import { createPublicClient, http } from "viem";

// Klienti lexon zinxhirin. 🙂
const client = createPublicClient({ transport: http(process.env.RPC_URL) });

export async function height() {
  return client.getBlockNumber();
}
