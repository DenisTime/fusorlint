import { createPublicClient, http } from "viem";
import { JsonRpcProvider } from "ethers";

const client = createPublicClient({ transport: http(process.env.RPC_URL) });
const provider = new JsonRpcProvider(process.env.RPC_URL);
const { request } = client;

export async function raw(hash: string) {
  await client.request({ method: "eth_getLogs", params: [{}] });
  await provider.send("eth_newFilter", []);
  await request({ method: "debug_traceTransaction", params: [hash] });
  await client.request({ params: [], method: `eth_getBlockTransactionCountByNumber` });
  await provider.send("txpool_content", []);
}
