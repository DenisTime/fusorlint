import { createPublicClient, http } from "viem";

const client = createPublicClient({ transport: http(process.env.RPC_URL) });

export async function inspect(hash: `0x${string}`) {
  const height = await client.getBlockNumber();
  const balance = await client.getBalance({ address: "0x0" });
  const block = await client.getBlock({ blockNumber: height }); // flagged
  const tx = await client.getTransaction({ hash });
  const receipt = await client.getTransactionReceipt({ hash });
  const code = await client.getCode({ address: "0x0" });
  return { balance, block, tx, receipt, code };
}
